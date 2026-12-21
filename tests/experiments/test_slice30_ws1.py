"""Tests for Slice 30 WS-1: live ReaderJudgeClient, Track 1 adapter fixes, and TC-5 allowlist/CPU baseline."""

from __future__ import annotations

import hashlib
import json
import sys
import types
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from experiments import tc5_gpu_v2
from experiments.adapters import _common, fathomdb_track1, sqlite_fts5


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _install_fake_genai(
    monkeypatch: pytest.MonkeyPatch,
    responses: list[tuple[str, int, int]],
) -> list[dict[str, Any]]:
    """Install a fake google.genai module into sys.modules and record calls."""
    recorded: list[dict[str, Any]] = []
    queue = list(responses)

    class _FakeModels:
        def generate_content(
            self, *, model: str, contents: str, config: dict[str, Any] | None = None
        ) -> Any:
            recorded.append({"model": model, "contents": contents, "config": config})
            text, p_tok, c_tok = queue.pop(0)
            return SimpleNamespace(
                text=text,
                usage_metadata=SimpleNamespace(
                    prompt_token_count=p_tok,
                    candidates_token_count=c_tok,
                    total_token_count=p_tok + c_tok,
                ),
            )

    class _FakeClient:
        def __init__(self, *, api_key: str) -> None:
            self.api_key = api_key
            self.models = _FakeModels()

    fake_genai = types.ModuleType("google.genai")
    fake_genai.Client = _FakeClient  # type: ignore[attr-defined]
    fake_google = types.ModuleType("google")
    fake_google.genai = fake_genai  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "google", fake_google)
    monkeypatch.setitem(sys.modules, "google.genai", fake_genai)
    return recorded


def test_reader_judge_client_live_genai_and_fail_closed(monkeypatch: pytest.MonkeyPatch):
    monkeypatch.delenv("GEMINI_API_KEY", raising=False)
    monkeypatch.delenv("GOOGLE_API_KEY", raising=False)
    client_no_key = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": False}
    )
    with pytest.raises(RuntimeError, match="GEMINI_API_KEY"):
        client_no_key.answer("What is X?", [{"id": "d1", "body": "X is 42"}])

    monkeypatch.setenv("GEMINI_API_KEY", "test-key")
    recorded = _install_fake_genai(
        monkeypatch,
        [
            (
                json.dumps(
                    {
                        "answer": "X is 42 [d1].",
                        "cited_ids": ["d1"],
                        "abstained": False,
                    }
                ),
                1000,
                200,
            ),
            (
                json.dumps(
                    {
                        "correct": True,
                        "grounded": True,
                        "attributed": True,
                        "temporal_correct": True,
                    }
                ),
                500,
                50,
            ),
        ],
    )
    client = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": False}
    )
    ans = client.answer("What is X?", [{"id": "d1", "body": "X is 42"}], item_id="q1")
    assert ans["dry_run"] is False
    assert ans["answer"] == "X is 42 [d1]."
    assert ans["cited_ids"] == ["d1"]
    assert ans["abstained"] is False
    assert ans["prompt_tokens"] == 1000
    assert ans["completion_tokens"] == 200
    assert ans["cost_usd"] > 0.0

    judged = client.judge("What is X?", ans["answer"], "X is 42", item_id="q1")
    assert judged["dry_run"] is False
    assert judged["correct"] is True
    assert judged["grounded"] is True
    assert judged["attributed"] is True
    assert judged["temporal_correct"] is True
    assert judged["cost_usd"] > 0.0
    assert len(recorded) == 2
    assert recorded[0]["model"] == "gemini-4-hydrogen"


def test_reader_judge_client_enforces_budget_cap(monkeypatch: pytest.MonkeyPatch):
    monkeypatch.setenv("GEMINI_API_KEY", "test-key")
    _install_fake_genai(
        monkeypatch,
        [
            (
                json.dumps({"answer": "ok", "cited_ids": ["d1"], "abstained": False}),
                10_000_000,
                5_000_000,
            )
        ],
    )
    client = _common.ReaderJudgeClient(
        {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": False}
    )
    with pytest.raises(_common.BudgetExceededError, match="exceeds cap"):
        client.answer("q", [{"id": "d1", "body": "body"}])


def test_evaluate_track1_run_checkpoint_resume_citations_and_query_classes(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    corpus_path = tmp_path / "corpus.json"
    queries_path = tmp_path / "queries.json"
    gold_path = tmp_path / "gold.json"

    corpus_path.write_text(
        json.dumps(
            [
                {"id": "d1", "body": "alpha fact", "revision_id": "d1:r1"},
                {"id": "d2", "body": "beta fact", "revision_id": "d2:r2", "valid_from": 100},
                {"id": "d3", "body": "gamma hop", "edges": [{"to": "d1", "kind": "cites"}]},
            ]
        ),
        encoding="utf-8",
    )
    queries_path.write_text(
        json.dumps(
            [
                {"id": "q1", "text": "alpha", "query_class": "exact-ID"},
                {"id": "q2", "text": "reworded beta", "query_class": "paraphrase"},
                {"id": "q3", "text": "latest beta", "query_class": "conflicting-revision", "valid_as_of": 200},
                {"id": "q4", "text": "missing", "query_class": "missing-evidence abstention", "expected_abstention": True},
                {"id": "q5", "text": "gamma", "query_class": "graph-hop", "depth": 2},
            ]
        ),
        encoding="utf-8",
    )
    gold_path.write_text(
        json.dumps(
            {
                "q1": {"relevant_ids": ["d1"], "cited_ids": ["d1"], "answer": "alpha"},
                "q2": {"relevant_ids": ["d2"], "cited_ids": ["d2"], "answer": "beta"},
                "q3": {"relevant_ids": ["d2"], "cited_ids": ["d2"], "answer": "beta", "valid_as_of": 200},
                "q4": {"relevant_ids": [], "cited_ids": [], "answer": "INSUFFICIENT_EVIDENCE", "expected_abstention": True},
                "q5": {"relevant_ids": ["d3", "d1"], "cited_ids": ["d3"], "answer": "gamma"},
            }
        ),
        encoding="utf-8",
    )

    definition = {
        "case_id": "ws1-answer-resume",
        "scoreboard": "answer",
        "product": {"name": "Test", "version": "1.0", "deployment": "embedded"},
        "evidence": {"kind": "local", "reference_url": None},
        "workload": {"name": "dc", "items": 3, "queries": 5, "search_mode": "fts", "top_k": 5},
        "measurement": {"repetitions": 1, "seed": 1},
        "settings": {},
    }
    inputs = {"corpus": corpus_path, "queries": queries_path, "gold": gold_path}
    ckpt_root = tmp_path / "ckpts"

    call_counts = {"answer": 0, "judge": 0}

    def _fake_answer(self: Any, query: str, evidence: Any, *, item_id: str | None = None) -> dict[str, Any]:
        call_counts["answer"] += 1
        if item_id == "q4":
            return {
                "answer": "INSUFFICIENT_EVIDENCE",
                "cited_ids": [],
                "abstained": True,
                "cost_usd": 0.10,
                "prompt_tokens": 100,
                "completion_tokens": 10,
                "total_tokens": 110,
            }
        # Include a hallucinated citation "d999" that is NOT in retrieved_ids to verify intersection
        first_id = str(evidence[0]["id"]) if evidence else "d1"
        return {
            "answer": f"ans {item_id}",
            "cited_ids": [first_id, "d999"],
            "abstained": False,
            "cost_usd": 0.10,
            "prompt_tokens": 100,
            "completion_tokens": 20,
            "total_tokens": 120,
        }

    def _fake_judge(
        self: Any,
        query: str,
        answer: str,
        gold_ref: Any,
        *,
        item_id: str | None = None,
        evidence: Any = None,
        cited_ids: Any = None,
    ) -> dict[str, Any]:
        call_counts["judge"] += 1
        return {
            "correct": True,
            "grounded": True,
            "attributed": True,
            "temporal_correct": True,
            "cost_usd": 0.05,
            "prompt_tokens": 50,
            "completion_tokens": 5,
            "total_tokens": 55,
        }

    monkeypatch.setattr(_common.ReaderJudgeClient, "answer", _fake_answer)
    monkeypatch.setattr(_common.ReaderJudgeClient, "judge", _fake_judge)

    def _search(q: dict[str, Any], top_k: int) -> list[dict[str, Any]]:
        mapping = {
            "q1": [{"id": "d1", "body": "alpha fact", "scope": "default", "score": 1.0}],
            "q2": [{"id": "d2", "body": "beta fact", "scope": "default", "score": 1.0}],
            "q3": [{"id": "d2", "body": "beta fact", "scope": "default", "score": 1.0}],
            "q4": [],
            "q5": [{"id": "d3", "body": "gamma hop", "scope": "default", "score": 1.0}],
        }
        return mapping[q["id"]]

    ctx = {
        "checkpoint_root": str(ckpt_root),
        "budget": {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True},
    }
    res1 = sqlite_fts5.evaluate_track1_run(
        definition,
        inputs,
        tmp_path / "run1",
        context=ctx,
        product_version="1.0",
        ingest_fn=lambda c: 0.01,
        search_fn=_search,
        storage_bytes_fn=lambda: 1024,
    )
    assert call_counts == {"answer": 5, "judge": 5}
    assert res1["metrics"]["cost_usd"] == pytest.approx(0.75)
    assert res1["metrics"]["exact_citation_accuracy"] == pytest.approx(1.0)
    assert res1["metrics"]["abstention_f1"] == pytest.approx(1.0)
    summary = json.loads((tmp_path / "run1" / "summary.json").read_text(encoding="utf-8"))
    assert set(summary["query_classes"]) == {
        "exact-ID",
        "paraphrase",
        "conflicting-revision",
        "missing-evidence abstention",
        "graph-hop",
    }

    # Resume with the same checkpoint_root: zero new calls, zero double-counting
    res2 = sqlite_fts5.evaluate_track1_run(
        definition,
        inputs,
        tmp_path / "run2",
        context=ctx,
        product_version="1.0",
        ingest_fn=lambda c: 0.01,
        search_fn=_search,
        storage_bytes_fn=lambda: 1024,
    )
    assert call_counts == {"answer": 5, "judge": 5}
    assert res2["metrics"]["cost_usd"] == pytest.approx(0.75)


def test_fathomdb_track1_projections_drain_single_search_graph_and_temporal(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    corpus_path = tmp_path / "corpus.json"
    queries_path = tmp_path / "queries.json"
    gold_path = tmp_path / "gold.json"

    corpus_path.write_text(
        json.dumps(
            [
                {
                    "id": "d1",
                    "body": "doc one",
                    "scope": "s1",
                    "valid_from": 10,
                    "valid_until": 500,
                    "edges": [{"to": "d2", "kind": "relates_to"}],
                },
                {"id": "d2", "body": "doc two", "scope": "s1"},
            ]
        ),
        encoding="utf-8",
    )
    queries_path.write_text(
        json.dumps(
            [
                {"id": "q1", "text": "doc one", "scope": "s1", "valid_as_of": 200},
                {"id": "q2", "text": "doc one", "scope": "s1", "query_class": "graph-hop", "depth": 2},
            ]
        ),
        encoding="utf-8",
    )
    gold_path.write_text(
        json.dumps({"q1": ["d1"], "q2": ["d1", "d2"]}),
        encoding="utf-8",
    )

    events: dict[str, Any] = {
        "projections": None,
        "drain_timeouts": [],
        "search_calls": 0,
        "evidence_calls": 0,
        "expand_calls": 0,
        "views": [],
        "writes": [],
    }

    class _FakeEngine:
        def configure_projections(self, specs: list[Any]) -> None:
            events["projections"] = specs

        def write(self, rows: list[dict[str, Any]]) -> None:
            events["writes"].append(rows)

        def drain(self, timeout_s: int = 30) -> None:
            events["drain_timeouts"].append(timeout_s)

        def freeze_read_context(self, ctx: Any) -> Any:
            events["views"].append(ctx.view.valid_as_of)
            return ctx

        def search(self, *args: Any, **kwargs: Any) -> Any:
            events["search_calls"] += 1
            return SimpleNamespace(results=[])

        def search_with_evidence(self, req: Any) -> Any:
            events["evidence_calls"] += 1
            hit = SimpleNamespace(
                id=SimpleNamespace(value="d1"),
                body="doc one",
                kind="doc",
                score=0.9,
                properties={"scope": "s1", "revision_id": "d1:rev-1", "source_offset": 0},
            )
            ev = SimpleNamespace(evidence_ref="ref-1", result_index=0)
            return SimpleNamespace(search_result=SimpleNamespace(results=[hit]), evidence=[ev])

        def resolve_evidence(self, req: Any) -> Any:
            return SimpleNamespace(artifact_revision_id="d1:rev-1", properties={"scope": "s1"})

        def search_expand_frozen(self, query: str, ctx: Any, depth: int, *, limit: int = 10) -> Any:
            events["expand_calls"] += 1
            seed_hit = SimpleNamespace(
                id=SimpleNamespace(value="d1"),
                body="doc one",
                kind="doc",
                score=0.9,
                properties={"scope": "s1", "revision_id": "d1:rev-1", "source_offset": 0},
            )
            exp_node = SimpleNamespace(
                node=SimpleNamespace(
                    id=SimpleNamespace(value="d2"),
                    logical_id="d2",
                    body="doc two",
                    kind="doc",
                    properties={"scope": "s1", "revision_id": "d2:rev-1", "source_offset": 0},
                ),
                hop_count=1,
            )
            return SimpleNamespace(search_hits=[seed_hit], expanded=[exp_node])

        def close(self) -> None:
            pass

    db_dir = tmp_path / "prep"
    db_dir.mkdir()
    doc_file = db_dir / "doctor.json"
    cfg_file = db_dir / "cfg.json"
    doc_file.write_text("{}")
    cfg_file.write_text("{}")
    db_file = db_dir / "fathomdb.sqlite"
    db_file.write_text("")

    monkeypatch.setattr(
        fathomdb_track1,
        "prepare_test_database",
        lambda *a, **kw: SimpleNamespace(
            database_path=db_file, doctor_path=doc_file, config_path=cfg_file
        ),
    )
    monkeypatch.setattr(fathomdb_track1.Engine, "open", staticmethod(lambda *a, **kw: _FakeEngine()))

    definition = {
        "case_id": "ws1-fathomdb-hybrid",
        "scoreboard": "retrieval",
        "product": {"name": "FathomDB", "version": "0.8.35", "deployment": "embedded"},
        "evidence": {"kind": "local", "reference_url": None},
        "workload": {"name": "dc", "items": 2, "queries": 2, "search_mode": "hybrid", "top_k": 5},
        "measurement": {"repetitions": 1, "seed": 1},
        "settings": {"drain_timeout_s": 1200, "resolve_evidence": True},
    }
    res = fathomdb_track1.run(
        definition,
        {"corpus": corpus_path, "queries": queries_path, "gold": gold_path},
        tmp_path / "out",
        context={},
    )
    assert res["status"] == "complete"
    assert events["drain_timeouts"] == [1200]
    assert events["search_calls"] == 0  # single-search evidence path
    assert events["evidence_calls"] > 0
    assert events["expand_calls"] > 0
    assert 200 in events["views"]
    assert any(
        getattr(spec, "name", None) == "dense" and getattr(spec, "vector", False) is True
        for spec in events["projections"]
    )
    assert any(
        isinstance(batch, list) and batch and "edge" in batch[0]
        for batch in events["writes"]
    )


def test_sqlite_vec_uses_384d_precomputed_embeddings(tmp_path: Path):
    sqlite_vec = pytest.importorskip("sqlite_vec")
    assert sqlite_vec is not None
    from experiments.adapters import sqlite_vec_stack

    dim = 384
    emb_a = [1.0] + [0.0] * (dim - 1)
    emb_b = [0.0, 1.0] + [0.0] * (dim - 2)
    corpus_path = tmp_path / "corpus.json"
    queries_path = tmp_path / "queries.json"
    gold_path = tmp_path / "gold.json"
    corpus_path.write_text(
        json.dumps(
            [
                {"id": "d1", "body": "unrelated text one", "embedding": emb_a},
                {"id": "d2", "body": "unrelated text two", "embedding": emb_b},
            ]
        ),
        encoding="utf-8",
    )
    queries_path.write_text(
        json.dumps([{"id": "q1", "text": "completely different", "embedding": emb_b}]),
        encoding="utf-8",
    )
    gold_path.write_text(json.dumps({"q1": ["d2"]}), encoding="utf-8")

    definition = {
        "case_id": "ws1-vec-384",
        "scoreboard": "retrieval",
        "product": {"name": "SQLite-Vec", "version": "1.0", "deployment": "embedded"},
        "evidence": {"kind": "local", "reference_url": None},
        "workload": {"name": "w", "items": 2, "queries": 1, "search_mode": "vector", "top_k": 2},
        "measurement": {"repetitions": 1, "seed": 1},
        "settings": {},
    }
    res = sqlite_vec_stack.run(
        definition,
        {"corpus": corpus_path, "queries": queries_path, "gold": gold_path},
        tmp_path / "out",
    )
    assert res["metrics"]["recall_at_5"] == pytest.approx(1.0)


def test_tc5_gpu_v2_accepts_0834_and_0835_and_cpu_baseline(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    for rel, pkg_ver in (("0.8.34", "0.8.34"), ("0.8.35", "0.8.34"), ("0.8.35", "0.8.35")):
        cfg_path = tmp_path / f"cfg-{rel}-{pkg_ver}.json"
        cfg_path.write_text(
            json.dumps(
                {
                    "schema_version": "tc5-gpu-execution.v2",
                    "program_track": "SCALE-01",
                    "release": rel,
                    "arms": {"bridge": 7667, "primary": 17272},
                    "measurement": {
                        "candidate_k": 192,
                        "top_k": 10,
                        "query_count": 100,
                        "bootstrap_resamples": 1000,
                        "query_select_seed": "0x0E77C0125E1EC7",
                        "bootstrap_seed": "0x0E77B007574A9",
                        "ground_truth": "exact-f32-same-model-top-10",
                        "sut": "pre-fusion-1bit-k192-f32-rerank-vector-stage",
                    },
                    "inputs": {
                        "corpus_root": "/tmp/c",
                        "corpus_index": "idx.json",
                        "corpus_index_sha256": "a" * 64,
                        "qualified_manifest": "/tmp/m.json",
                        "qualified_manifest_sha256": "b" * 64,
                        "bridge_selection": "all-query-sources-then-qualified-manifest-order",
                        "model_asset_directory": "/tmp/model",
                        "model_asset_digest": "c" * 64,
                    },
                    "runtime": {
                        "python": "/usr/bin/python3",
                        "fathomdb_bin": "/usr/bin/fathomdb",
                        "embed_device": "cuda:0",
                        "cuda_uuid": "GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b",
                        "binary_feature": "tc5-benchmark-cuda",
                    },
                    "claim_boundary": "fidelity_and_uncertainty_only",
                    "candidate": {
                        "sha": "0" * 40,
                        "version": rel,
                        "package_version": pkg_ver,
                        "python_wheel": "/tmp/w.whl",
                        "python_wheel_sha256": "d" * 64,
                        "fathomdb_bin_sha256": "e" * 64,
                        "benchmark_binary": "/tmp/bin",
                        "benchmark_binary_sha256": "f" * 64,
                    },
                }
            ),
            encoding="utf-8",
        )
        loaded = tc5_gpu_v2.load_config(cfg_path)
        assert loaded.release == rel
        assert loaded.package_version == pkg_ver

    # CPU baseline runner test with mocked engine and binary
    corpus_dir = tmp_path / "tc5-10000"
    corpus_dir.mkdir()
    (corpus_dir / "corpus.json").write_text(
        json.dumps([{"id": "doc-1", "body": "hello world"}]), encoding="utf-8"
    )
    (corpus_dir / "queries.json").write_text(
        json.dumps([{"id": "q-1", "text": "hello"}]), encoding="utf-8"
    )
    fake_bin = tmp_path / "fathomdb-tc5-benchmark"
    fake_bin.write_text("#!/bin/sh\n", encoding="utf-8")
    db_file = tmp_path / "prep.sqlite"
    db_file.write_text("sqlite", encoding="utf-8")

    class _FakeCpuEngine:
        def configure_projections(self, specs: Any) -> None:
            pass

        def write(self, rows: Any) -> None:
            pass

        def drain(self, timeout_s: int = 1800) -> None:
            pass

        def close(self) -> None:
            pass

    monkeypatch.setattr(
        tc5_gpu_v2,
        "prepare_test_database",
        lambda *a, **kw: SimpleNamespace(database_path=db_file),
    )
    import fathomdb

    monkeypatch.setattr(fathomdb.Engine, "open", staticmethod(lambda *a, **kw: _FakeCpuEngine()))

    def _fake_run(cmd: list[str], **kwargs: Any) -> Any:
        assert kwargs["env"]["CUDA_VISIBLE_DEVICES"] == ""
        res_idx = cmd.index("--result") + 1
        Path(cmd[res_idx]).write_text(
            json.dumps(
                {
                    "version": 1,
                    "status": "measurement_complete",
                    "recall_at_top_k": 0.9,
                    "rerank_ids_digest": "a" * 64,
                    "ground_truth_ids_digest": "b" * 64,
                }
            ),
            encoding="utf-8",
        )
        return SimpleNamespace(returncode=0)

    monkeypatch.setattr(tc5_gpu_v2.subprocess, "run", _fake_run)
    receipt_path = tc5_gpu_v2.run_tc5_cpu_baseline(
        corpus_dir,
        output_root=tmp_path / "cpu-out",
        binary=fake_bin,
        model_asset_directory=tmp_path / "model",
        model_asset_digest="c" * 64,
        release="0.8.35",
    )
    receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
    assert receipt["schema_version"] == "tc5-cpu-arm-result.v2"
    assert receipt["metrics"]["recall_at_10"] == pytest.approx(0.9)
    assert receipt["provenance"]["embed_device"] == "cpu"
