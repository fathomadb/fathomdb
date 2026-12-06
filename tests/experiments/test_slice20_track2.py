"""Tests for Slice 20 WS-3: Track 2 adapters (naive_rag, fathomdb, mem0, graphiti)."""

from __future__ import annotations

import hashlib
import json
import shutil
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest

from experiments import competitive_product, competitive_runner
from experiments.adapters import _common


_ALL_ANSWER_METRICS = [
    "accuracy",
    "f1",
    "grounded_rate",
    "attribution_rate",
    "temporal_correctness",
    "cost_usd",
    "p50_ms",
    "p95_ms",
    "answer_ms",
    "judge_ms",
    "tokens_per_verified_answer",
    "tool_calls_per_verified_answer",
]

_REPO_ROOT = Path(__file__).resolve().parents[2]


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _write_track2_fixture(tmp_path: Path) -> dict[str, Path]:
    corpus = tmp_path / "corpus.json"
    sessions = tmp_path / "sessions.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"

    corpus.write_text(
        json.dumps(
            [
                {
                    "id": "d1",
                    "body": "Alice moved to Seattle in January 2024 to join the cloud team.",
                    "session_id": "s1",
                    "timestamp": "2024-01-15T10:00:00Z",
                },
                {
                    "id": "d2",
                    "body": "Bob prefers espresso over tea during morning standups.",
                    "session_id": "s1",
                    "timestamp": "2024-01-15T10:05:00Z",
                },
                {
                    "id": "d3",
                    "body": "Alice later transferred from Seattle to Portland in June 2025.",
                    "session_id": "s2",
                    "timestamp": "2025-06-01T09:00:00Z",
                },
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    sessions.write_text(
        json.dumps(
            [
                {
                    "session_id": "s3",
                    "timestamp": "2025-07-10T14:00:00Z",
                    "turns": [
                        {
                            "id": "d4",
                            "body": "Carol confirmed the Portland office uses solar power.",
                        }
                    ],
                }
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    queries.write_text(
        json.dumps(
            [
                {"id": "q1", "text": "What does Bob prefer during morning standups?", "category": "factoid"},
                {"id": "q2", "text": "When did Alice move to Seattle?", "category": "temporal"},
                {"id": "q3", "text": "Which office uses solar power where Alice transferred?", "category": "multi-session"},
                {"id": "q4", "text": "Where did Alice transfer in June 2025?", "category": "knowledge-update"},
                {"id": "q5", "text": "zzzzqqqqxxxx nonexistent quantum unicorn protocol?", "category": "abstention"},
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    gold.write_text(
        json.dumps(
            {
                "q1": {"answer": "espresso"},
                "q2": {"answer": "January 2024"},
                "q3": {"answer": "Portland office"},
                "q4": {"answer": "Portland"},
                "q5": {"answer": "INSUFFICIENT_EVIDENCE"},
            }
        )
        + "\n",
        encoding="utf-8",
    )
    return {
        "corpus": corpus,
        "sessions": sessions,
        "queries": queries,
        "gold": gold,
    }


def _write_plan(
    tmp_path: Path,
    *,
    name: str,
    case_id: str,
    product_name: str,
    adapter_id: str,
    adapter_path: Path,
    fixture: dict[str, Path],
    settings: dict[str, Any],
) -> Path:
    plan_file = tmp_path / f"{name}.json"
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
                    "case_id": case_id,
                    "scoreboard": "answer",
                    "product": {
                        "name": product_name,
                        "version": "0.8.35",
                        "deployment": "embedded",
                    },
                    "evidence": {"kind": "local", "reference_url": None},
                    "workload": {
                        "name": "track2-mini",
                        "corpus_sha256": _sha(fixture["corpus"]),
                        "queries_sha256": _sha(fixture["queries"]),
                        "items": 3,
                        "queries": 5,
                        "search_mode": "hybrid",
                        "top_k": 3,
                        "filter": "none",
                    },
                    "measurement": {
                        "boundary": "e2e",
                        "cache_state": "steady",
                        "concurrency": 1,
                        "repetitions": 1,
                        "seed": 42,
                    },
                    "target_hardware": {
                        "cpu": "test",
                        "cores": 4,
                        "ram_gib": 16,
                        "storage": "ssd",
                        "gpu": "none",
                    },
                    "settings": settings,
                },
                "adapter": {
                    "protocol": "competitive.adapter.v1",
                    "id": adapter_id,
                    "path": str(adapter_path),
                    "sha256": _sha(adapter_path),
                    "timeout_s": 60,
                },
                "inputs": {
                    k: {"path": str(p), "sha256": _sha(p)}
                    for k, p in fixture.items()
                },
                "output": {
                    "schema_version": "competitive.result.v2",
                    "metrics": _ALL_ANSWER_METRICS,
                },
            }
        )
        + "\n",
        encoding="utf-8",
    )
    return plan_file


def test_naive_rag_track2_dry_run_and_checkpoint_resume(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    fixture = _write_track2_fixture(tmp_path)
    adapter_path = _REPO_ROOT / "experiments" / "adapters" / "naive_rag_track2.py"
    plan_file = _write_plan(
        tmp_path,
        name="naive-rag-plan",
        case_id="track2-naive-rag-dry",
        product_name="NaiveRAG",
        adapter_id="naive-rag-track2",
        adapter_path=adapter_path,
        fixture=fixture,
        settings={"chunk_size": 256, "chunk_overlap": 32, "embedder": "deterministic"},
    )

    out1 = tmp_path / "out1"
    ckpt_dir = tmp_path / "checkpoints"
    receipts = tmp_path / "receipts"

    # Simulate an interrupted run that completed q1 and q2 before crashing
    pre_store = _common.CheckpointStore(ckpt_dir)
    for qid in ("q1", "q2"):
        pre_store.record(
            qid,
            {
                "item_id": qid,
                "category": "factoid" if qid == "q1" else "temporal",
                "answer": f"pre-{qid}",
                "cited_ids": ["d1"],
                "abstained": False,
                "correct": True,
                "f1": 1.0,
                "grounded": True,
                "attributed": True,
                "temporal_correct": True,
                "answer_ms": 1.0,
                "judge_ms": 1.0,
                "total_ms": 2.5,
            },
            cost_usd=0.0,
            prompt_tokens=0,
            completion_tokens=0,
            tool_calls=1,
        )

    # Resume into a fresh output_root with the shared checkpoint_root
    _, run_dir1 = competitive_runner.run_experiment(
        plan_file,
        out1,
        receipts,
        ts=datetime(2026, 12, 6, 1, 0, tzinfo=UTC),
        checkpoint_root=ckpt_dir,
    )
    rec1 = json.loads((run_dir1 / "record.json").read_text(encoding="utf-8"))
    res1 = rec1["metrics"]["competitive_result"]
    assert res1["schema_version"] == "competitive.result.v2"
    assert res1["status"] == "complete"
    assert res1["metrics"]["cost_usd"] == 0.0
    assert set(res1["metrics"]) == set(_ALL_ANSWER_METRICS)

    row1 = competitive_product.validate_receipt(rec1, out1)
    assert row1["evidence_status"] == "verified_local"
    assert row1["comparability"] == "candidate_match"

    summary1 = json.loads((out1 / "summary.json").read_text(encoding="utf-8"))
    assert summary1["resumed_items"] == 2
    assert summary1["executed_items"] == 3
    assert summary1["peak_rss_mib"] > 0.0

    # Verify zero duplicate item entries in checkpoints.jsonl
    ckpt_lines = [
        json.loads(line)
        for line in (ckpt_dir / "checkpoints.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert [entry["item_id"] for entry in ckpt_lines] == ["q1", "q2", "q3", "q4", "q5"]

    # A second run against the same checkpoint_root resumes all 5 with 0 re-executions
    out2 = tmp_path / "out2"
    _, run_dir2 = competitive_runner.run_experiment(
        plan_file,
        out2,
        receipts,
        ts=datetime(2026, 12, 6, 1, 5, tzinfo=UTC),
        checkpoint_root=ckpt_dir,
    )
    summary2 = json.loads((out2 / "summary.json").read_text(encoding="utf-8"))
    assert summary2["resumed_items"] == 5
    assert summary2["executed_items"] == 0
    rec2 = json.loads((run_dir2 / "record.json").read_text(encoding="utf-8"))
    assert competitive_product.validate_receipt(rec2, out2)["evidence_status"] == "verified_local"


def test_fathomdb_track2_dry_run(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    pytest.importorskip("fathomdb")
    if shutil.which("fathomdb") is None:
        pytest.skip("fathomdb CLI not on PATH")
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    fixture = _write_track2_fixture(tmp_path)
    adapter_path = _REPO_ROOT / "experiments" / "adapters" / "fathomdb_track2.py"
    plan_file = _write_plan(
        tmp_path,
        name="fathomdb-plan",
        case_id="track2-fathomdb-dry",
        product_name="FathomDB",
        adapter_id="fathomdb-track2",
        adapter_path=adapter_path,
        fixture=fixture,
        settings={"embed_device": "cpu", "rerank_device": "cpu", "embedder": "none"},
    )
    out = tmp_path / "out"
    ckpt = tmp_path / "ckpt"
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        out,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 6, 1, 10, tzinfo=UTC),
        checkpoint_root=ckpt,
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    assert rec["metrics"]["competitive_result"]["status"] == "complete"
    assert rec["metrics"]["competitive_result"]["metrics"]["cost_usd"] == 0.0
    assert competitive_product.validate_receipt(rec, out)["evidence_status"] == "verified_local"
    assert (out / "track2-fathomdb-dry" / "fathomdb-doctor.v1.json").is_file()


def test_mem0_track2_dry_run(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    pytest.importorskip("mem0")
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    fixture = _write_track2_fixture(tmp_path)
    adapter_path = _REPO_ROOT / "experiments" / "adapters" / "mem0_track2.py"
    plan_file = _write_plan(
        tmp_path,
        name="mem0-plan",
        case_id="track2-mem0-dry",
        product_name="Mem0",
        adapter_id="mem0-track2",
        adapter_path=adapter_path,
        fixture=fixture,
        settings={"user_id": "track2-user"},
    )
    out = tmp_path / "out"
    ckpt = tmp_path / "ckpt"
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        out,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 6, 1, 15, tzinfo=UTC),
        checkpoint_root=ckpt,
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    assert rec["metrics"]["competitive_result"]["status"] == "complete"
    assert rec["metrics"]["competitive_result"]["metrics"]["cost_usd"] == 0.0
    assert competitive_product.validate_receipt(rec, out)["evidence_status"] == "verified_local"


def test_graphiti_track2_dry_run(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    pytest.importorskip("graphiti_core")
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    fixture = _write_track2_fixture(tmp_path)
    adapter_path = _REPO_ROOT / "experiments" / "adapters" / "graphiti_track2.py"
    plan_file = _write_plan(
        tmp_path,
        name="graphiti-plan",
        case_id="track2-graphiti-dry",
        product_name="Graphiti",
        adapter_id="graphiti-track2",
        adapter_path=adapter_path,
        fixture=fixture,
        settings={"group_id": "track2-group"},
    )
    out = tmp_path / "out"
    ckpt = tmp_path / "ckpt"
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        out,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 6, 1, 20, tzinfo=UTC),
        checkpoint_root=ckpt,
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    assert rec["metrics"]["competitive_result"]["status"] == "complete"
    assert rec["metrics"]["competitive_result"]["metrics"]["cost_usd"] == 0.0
    assert competitive_product.validate_receipt(rec, out)["evidence_status"] == "verified_local"


def test_fathomdb_track2_scope_filter_reads_user_id_and_isolates_cross_scope(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    from types import SimpleNamespace
    import experiments.adapters.fathomdb_track2 as ft2

    corpus_p = tmp_path / "corpus.json"
    queries_p = tmp_path / "queries.json"
    gold_p = tmp_path / "gold.json"
    corpus_p.write_text(
        json.dumps([
            {"id": "d1", "body": "alpha", "scope": "other-user"},
            {"id": "d2", "body": "alpha", "scope": "target-user"},
        ]),
        encoding="utf-8",
    )
    queries_p.write_text(
        json.dumps([{"id": "q1", "text": "alpha", "scope": "target-user"}]),
        encoding="utf-8",
    )
    gold_p.write_text(
        json.dumps([{"id": "q1", "answer": "alpha", "evidence_ids": ["d2"]}]),
        encoding="utf-8",
    )

    db_path = tmp_path / "track2.db"
    doctor_path = tmp_path / "doctor.json"
    doctor_path.write_text('{"status":"ok"}', encoding="utf-8")

    monkeypatch.setattr(
        ft2,
        "prepare_test_database",
        lambda *args, **kwargs: SimpleNamespace(
            database_path=db_path,
            doctor_path=doctor_path,
            config_path=doctor_path,
        ),
    )

    art_dir = tmp_path / "art"
    art_dir.mkdir()
    res = ft2.run(
        {
            "case_id": "ft2-scope-test",
            "scoreboard": "answer",
            "product": {"name": "FathomDB", "version": "0.8.34"},
            "workload": {"top_k": 5},
            "measurement": {"dry_run": True, "repetitions": 1, "warmup": 0},
            "settings": {"embedder": "none", "check_reranker": False},
        },
        {"corpus": corpus_p, "queries": queries_p, "gold": gold_p},
        art_dir,
    )
    assert res["status"] == "complete"
    ckpt_files = list((art_dir / "checkpoints").glob("*.jsonl"))
    assert len(ckpt_files) == 1
    ckpt_lines = ckpt_files[0].read_text(encoding="utf-8").splitlines()
    assert len(ckpt_lines) == 1
    payload = json.loads(ckpt_lines[0])["payload"]
    assert payload["cited_ids"] == ["d2"]
