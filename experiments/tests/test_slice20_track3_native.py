"""Slice 20 native real-DB Track 3 regression tests (FOLLOWUP-03 + EXT-P1-02).

Registered exclusively in ``experiment_native_runner_command`` (heavy tier in
``scripts/agent-test.sh``) because it exercises the real compiled ``fathomdb``
engine and on-disk SQLite storage. Zero live paid API calls occur here.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import sys
from pathlib import Path
from typing import Any

import fathomdb
import pytest

from experiments.adapters import _common, fathomdb_track3


def _sha_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _ensure_fathomdb_doctor_cli(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Provide a minimal ``fathomdb doctor`` stub only when the CLI binary is absent from PATH."""
    configured = os.environ.get("FATHOMDB_BIN")
    if configured and Path(configured).is_file():
        return
    if shutil.which("fathomdb") is not None:
        return
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    stub = bin_dir / "fathomdb"
    stub.write_text(
        f"#!{sys.executable}\n"
        "import json, sys\n"
        "sub = sys.argv[2] if len(sys.argv) > 2 else ''\n"
        "if sub == 'gpu':\n"
        "    print(json.dumps({'status': 'ok', 'device': 'cpu', 'cuda_available': False}))\n"
        "elif sub == 'platform':\n"
        "    print(json.dumps({'status': 'ok', 'platform': sys.platform}))\n"
        "elif sub == 'check-integrity':\n"
        "    print(json.dumps({'status': 'ok', 'ok': True}))\n"
        "else:\n"
        "    print(json.dumps({'status': 'ok'}))\n",
        encoding="utf-8",
    )
    stub.chmod(0o755)
    monkeypatch.setenv("FATHOMDB_BIN", str(stub))


def test_s20_native_fathomdb_track3_scope_observation_and_rankings_recompute(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    """Real FathomDB engine Track 3 run enforces native scope isolation and emits recomputable rankings.jsonl."""
    _ensure_fathomdb_doctor_cli(monkeypatch, tmp_path)
    nodes = [
        {"id": "a1", "body": "tenant alpha root node", "scope": "alpha"},
        {"id": "a2", "body": "tenant alpha hop target", "scope": "alpha"},
        {"id": "b1", "body": "tenant beta secret neighbor", "scope": "beta"},
    ]
    edges = [
        {"from": "a1", "to": "a2", "kind": "relates"},
        {"from": "a1", "to": "b1", "kind": "relates"},
    ]
    queries = [
        {"id": "q1", "text": "alpha root", "seed_ids": ["a1"], "hops": 1, "scope": "alpha"},
        {"id": "q_abs", "text": "nonexistent xylophone query", "seed_ids": [], "hops": 1, "scope": "alpha"},
    ]
    gold = {
        "q1": {"evidence_ids": ["a1", "a2"], "path": ["a1", "a2"], "abstain": False},
        "q_abs": {"evidence_ids": [], "abstain": True},
    }

    corpus_path = tmp_path / "corpus.json"
    edges_path = tmp_path / "edges.json"
    queries_path = tmp_path / "queries.json"
    gold_path = tmp_path / "gold.json"
    corpus_path.write_text(json.dumps(nodes), encoding="utf-8")
    edges_path.write_text(json.dumps(edges), encoding="utf-8")
    queries_path.write_text(json.dumps(queries), encoding="utf-8")
    gold_path.write_text(json.dumps(gold), encoding="utf-8")

    art = tmp_path / "art_native"
    art.mkdir()
    definition: dict[str, Any] = {
        "case_id": "s20-native-track3-scope-and-rankings",
        "scoreboard": "retrieval",
        "product": {"name": "FathomDB", "version": getattr(fathomdb, "__version__", "0.8.39")},
        "settings": {"embedder": "none"},
        "workload": {"top_k": 10},
        "measurement": {"seed": 7},
        "target_hardware": {
            "cpu": "local",
            "cores": 1,
            "ram_gib": 1.0,
            "storage": "ssd",
            "gpu": "none",
        },
    }
    res = fathomdb_track3.run(
        definition,
        {"corpus": corpus_path, "edges": edges_path, "queries": queries_path, "gold": gold_path},
        art,
        context={"budget": {"dry_run": True, "cap_usd": 0.0, "reader_judge_model": "gemini-hydrogen"}},
    )
    assert res["status"] == "complete"
    assert res["metrics"]["scope_isolation_violations"] == pytest.approx(0.0)

    summary = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    assert summary["scope_observation"]["mode"] == "native_scope_constrained"
    assert summary["scope_observation"]["scope_observation_complete"] is True
    assert summary["scope_observation"]["raw_scope_violations_total"] == 0
    assert (
        summary["scope_observation"]["raw_candidate_count"]
        >= summary["scope_observation"]["final_candidate_count"]
    )
    assert summary["fathomdb_version"] == getattr(fathomdb, "__version__", "0.0.0")
    assert summary["cutoff_k"] == 10
    assert "inputs_sha256" in summary and "corpus" in summary["inputs_sha256"]

    r_meta = summary["per_query_rankings"]
    r_path = Path(r_meta["path"])
    assert r_path.is_file()
    assert r_meta["sha256"] == _sha_bytes(r_path.read_bytes())
    assert r_meta["rows"] == 2
    ranking_rows = {
        row["query_id"]: row
        for row in (json.loads(line) for line in r_path.read_text(encoding="utf-8").splitlines() if line.strip())
    }
    assert "b1" not in ranking_rows["q1"]["retrieved_ids"]
    assert (
        ranking_rows["q1"]["scope_observation"]["raw_candidate_count"]
        >= ranking_rows["q1"]["scope_observation"]["final_candidate_count"]
    )

    recomp = _common.recompute_track3_metrics_from_rankings(r_path)
    for key in ("recall_at_5", "recall_at_10", "ndcg_at_10", "mrr", "complete_support_at_10"):
        assert res["metrics"][key] == pytest.approx(recomp["all_queries"][key], abs=1e-12)
    assert recomp["answerable_only"]["queries"] == 1
    assert recomp["answerable_only"]["recall_at_10"] == pytest.approx(1.0)
    assert recomp["answerable_only"]["complete_support_at_10"] == pytest.approx(1.0)
