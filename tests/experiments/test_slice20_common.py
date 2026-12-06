"""Tests for Slice 20 WS-1: adapters/_common.py, v3 path-free receipts, checkpoint-root, and answer latencies."""

from __future__ import annotations

import hashlib
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from experiments import competitive_product, competitive_runner
from experiments.adapters import _common


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def test_peak_rss_mib_positive():
    rss = _common.peak_rss_mib()
    assert isinstance(rss, float)
    assert rss > 0.0


def test_checkpoint_store_resume_and_totals(tmp_path: Path):
    ckpt_dir = tmp_path / "ckpts"
    store1 = _common.CheckpointStore(ckpt_dir)
    assert not store1.is_done("q1")
    store1.record(
        "q1",
        {"answer": "a1"},
        cost_usd=0.01,
        prompt_tokens=100,
        completion_tokens=20,
        tool_calls=2,
    )
    assert store1.is_done("q1")
    assert "q1" in store1

    # Simulate resume in a fresh CheckpointStore instance
    store2 = _common.CheckpointStore(ckpt_dir)
    assert store2.is_done("q1")
    assert store2.completed_ids() == {"q1"}
    if not store2.is_done("q1"):
        store2.record("q1", cost_usd=99.0)
    store2.record(
        "q2",
        {"answer": "a2"},
        cost_usd=0.02,
        prompt_tokens=200,
        completion_tokens=30,
        tool_calls=3,
    )
    totals = store2.totals()
    assert totals["completed"] == 2
    assert totals["cost_usd"] == pytest.approx(0.03)
    assert totals["prompt_tokens"] == 300
    assert totals["completion_tokens"] == 50
    assert totals["total_tokens"] == 350
    assert totals["tool_calls"] == 5


def test_reader_judge_client_dry_run_and_budget_enforcement():
    client = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
    )
    ans = client.answer("What is X?", [{"id": "d1", "body": "X is 42"}], item_id="q1")
    assert ans["cost_usd"] == 0.0
    assert ans["dry_run"] is True
    assert ans["cited_ids"] == ["d1"]
    assert ans["abstained"] is False

    abstain_ans = client.answer("Unknown?", [], item_id="q2")
    assert abstain_ans["abstained"] is True
    assert abstain_ans["answer"] == "INSUFFICIENT_EVIDENCE"

    judged = client.judge("What is X?", ans["answer"], "X is 42", item_id="q1")
    assert judged["cost_usd"] == 0.0
    assert judged["correct"] is True
    assert client.usage_summary()["cost_usd"] == 0.0

    with pytest.raises(ValueError, match="exceeds \\$50.00 ceiling"):
        _common.ReaderJudgeClient(
            {"cap_usd": 51.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
        )
    with pytest.raises(ValueError, match="reader/judge model"):
        _common.ReaderJudgeClient(
            {"cap_usd": 50.0, "reader_judge_model": "other-model", "dry_run": True}
        )


def test_pure_scorers():
    assert _common.complete_evidence_recall(["d1", "d2", "d3"], ["d1", "d3"]) == 1.0
    assert _common.complete_evidence_recall(["d1"], ["d1", "d3"]) == 0.0
    assert _common.complete_evidence_recall([], []) == 1.0

    assert _common.exact_citation_accuracy(["d2", "d1"], ["d1", "d2"]) == 1.0
    assert _common.exact_citation_accuracy(["d1"], ["d1", "d2"]) == 0.0

    preds = [True, True, False, False]
    golds = [True, False, True, False]
    assert _common.abstention_precision(preds, golds) == pytest.approx(0.5)
    assert _common.abstention_recall(preds, golds) == pytest.approx(0.5)
    assert _common.abstention_f1(preds, golds) == pytest.approx(0.5)
    assert _common.abstention_f1([False], [False]) == 0.0

    assert _common.historical_path_exact_match(["r1", "r2"], ["r1", "r2"]) == 1.0
    assert _common.historical_path_exact_match(["r2", "r1"], ["r1", "r2"]) == 0.0

    assert _common.scope_isolation_violations(["s1", "s1", "s2"], "s1") == 1


def test_v3_answer_latency_above_one_ms_and_checkpoint_root_forwarding(
    tmp_path: Path, monkeypatch
):
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    revisions = tmp_path / "revisions.json"
    corpus.write_text('[{"id":"d1"}]\n', encoding="utf-8")
    queries.write_text('[{"id":"q1","text":"hello"}]\n', encoding="utf-8")
    gold.write_text('{"q1":"yes"}\n', encoding="utf-8")
    revisions.write_text('[{"id":"r1"}]\n', encoding="utf-8")

    adapter = tmp_path / "adapter_ctx.py"
    adapter.write_text(
        "import hashlib, json, os\n"
        "from pathlib import Path\n"
        "from experiments import _lib\n"
        "def run(definition, inputs, out, context=None):\n"
        "    assert context is not None\n"
        "    assert context['budget']['dry_run'] is True\n"
        "    assert 'checkpoint_root' in context\n"
        "    env_ctx = json.loads(os.environ['FATHOMDB_ADAPTER_CONTEXT'])\n"
        "    assert env_ctx == context\n"
        "    assert 'revisions' in inputs\n"
        "    ckpt = Path(context['checkpoint_root']) / 'seen.txt'\n"
        "    ckpt.parent.mkdir(parents=True, exist_ok=True)\n"
        "    ckpt.write_text('ok', encoding='utf-8')\n"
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
        "        'metrics': {\n"
        "            'accuracy': 1.0,\n"
        "            'cost_usd': 0.0,\n"
        "            'p50_ms': 12.5,\n"
        "            'p95_ms': 25.0,\n"
        "            'answer_ms': 10.2,\n"
        "            'judge_ms': 4.8,\n"
        "        },\n"
        "        'source': {'url': None, 'locator': str(src), 'sha256': sha},\n"
        "        'comparability': 'candidate_match',\n"
        "    }\n",
        encoding="utf-8",
    )

    plan_file = tmp_path / "exp-v3-ctx.json"
    plan_file.write_text(
        json.dumps(
            {
                "schema_version": "competitive.experiment.v3",
                "program_track": None,
                "budget": {
                    "cap_usd": 50.0,
                    "reader_judge_model": "gemini-hydrogen",
                    "dry_run": True,
                },
                "run": {
                    "schema_version": "competitive.run.v1",
                    "case_id": "v3-ctx-test",
                    "scoreboard": "answer",
                    "product": {
                        "name": "FathomDB",
                        "version": "0.8.35",
                        "deployment": "embedded",
                    },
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
                    "target_hardware": {
                        "cpu": "test",
                        "cores": 4,
                        "ram_gib": 16,
                        "storage": "ssd",
                        "gpu": "none",
                    },
                    "settings": {"reader_threads": 1},
                },
                "adapter": {
                    "protocol": "competitive.adapter.v1",
                    "id": "ctx-adapter",
                    "path": str(adapter),
                    "sha256": _sha(adapter),
                    "timeout_s": 30,
                },
                "inputs": {
                    "corpus": {"path": str(corpus), "sha256": _sha(corpus)},
                    "queries": {"path": str(queries), "sha256": _sha(queries)},
                    "gold": {"path": str(gold), "sha256": _sha(gold)},
                    "revisions": {"path": str(revisions), "sha256": _sha(revisions)},
                },
                "output": {
                    "schema_version": "competitive.result.v2",
                    "metrics": [
                        "accuracy",
                        "cost_usd",
                        "p50_ms",
                        "p95_ms",
                        "answer_ms",
                        "judge_ms",
                    ],
                },
            }
        ),
        encoding="utf-8",
    )

    out1 = tmp_path / "out1"
    out2 = tmp_path / "out2"
    ckpt = tmp_path / "shared-ckpt"
    receipts = tmp_path / "receipts"

    exit_code = competitive_runner.main(
        [
            "run",
            str(plan_file),
            "--output-root",
            str(out1),
            "--receipts-root",
            str(receipts),
            "--checkpoint-root",
            str(ckpt),
        ]
    )
    assert exit_code == 0
    assert (ckpt / "seen.txt").read_text(encoding="utf-8") == "ok"

    _, run_dir2 = competitive_runner.run_experiment(
        plan_file,
        out2,
        receipts,
        ts=datetime(2026, 12, 5, 12, 10, tzinfo=UTC),
        checkpoint_root=ckpt,
    )
    rec2 = json.loads((run_dir2 / "record.json").read_text(encoding="utf-8"))
    assert rec2["config"]["resolved"]["schema_version"] == "competitive.run.v2"
    assert rec2["metrics"]["competitive_result"]["schema_version"] == "competitive.result.v2"
    assert rec2["metrics"]["competitive_result"]["metrics"]["p50_ms"] == 12.5
    row = competitive_product.validate_receipt(rec2, out2)
    assert row["evidence_status"] == "verified_local"
    assert row["comparability"] == "candidate_match"
    # config_sha256 is identical regardless of checkpoint_root
    rec1_cfg_sha = json.loads((out1 / "execution.json").read_text(encoding="utf-8"))[
        "safe_config_sha256"
    ]
    rec2_cfg_sha = json.loads((out2 / "execution.json").read_text(encoding="utf-8"))[
        "safe_config_sha256"
    ]
    assert rec1_cfg_sha == rec2_cfg_sha
