"""Tests for Slice 40 WS-1: Track 2 & Track 3 live-wiring, metering, circuit breaker, and oracle fixes."""

from __future__ import annotations

import json
import sys
import types
from pathlib import Path
from typing import Any

import pytest

from experiments import competitive_product, competitive_runner
from experiments.adapters import (
    _common,
    fathomdb_track2,
    fathomdb_track3,
    graphiti_track2,
    hipporag2_track3,
    kuzu_track3,
    mem0_track2,
    naive_rag_track2,
    surrealdb_track3,
)


def _write_track2_scoped_fixture(tmp_path: Path) -> dict[str, Path]:
    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(
        json.dumps(
            [
                {
                    "id": "d_alpha",
                    "body": "Project Orion uses cobalt batteries in scope alpha.",
                    "scope": "alpha",
                    "timestamp": "2024-01-10T00:00:00Z",
                },
                {
                    "id": "d_beta",
                    "body": "Project Orion uses sodium batteries in scope beta.",
                    "scope": "beta",
                    "timestamp": "2024-02-10T00:00:00Z",
                },
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    queries.write_text(
        json.dumps(
            [
                {
                    "id": "q1",
                    "text": "What batteries does Project Orion use?",
                    "category": "factoid",
                    "scope": "alpha",
                },
                {
                    "id": "q2",
                    "text": "When did Project Orion start?",
                    "category": "temporal",
                    "scope": "alpha",
                },
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    gold.write_text(
        json.dumps(
            {
                "q1": {"answer": "cobalt batteries", "evidence_ids": ["d_alpha"]},
                "q2": {"answer": "January 2024", "evidence_ids": ["d_alpha"]},
            }
        )
        + "\n",
        encoding="utf-8",
    )
    return {"corpus": corpus, "queries": queries, "gold": gold}


def _track2_definition(case_id: str, settings: dict[str, Any] | None = None) -> dict[str, Any]:
    return {
        "schema_version": "competitive.run.v1",
        "case_id": case_id,
        "scoreboard": "answer",
        "product": {"name": "test", "version": "0.1.0"},
        "target_hardware": {
            "cpu": "test",
            "cores": 4,
            "ram_gib": 8.0,
            "storage": "local",
            "gpu": "none",
        },
        "settings": settings or {},
        "workload": {"dataset": "custom", "top_k": 3},
        "measurement": {"repetitions": 1, "warmup": 0},
    }


def _write_track3_pred_fixture(tmp_path: Path) -> dict[str, Path]:
    corpus = tmp_path / "graph.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(
        json.dumps(
            {
                "nodes": [
                    {"id": "n1", "body": "Alice works at Acme", "scope": "s1", "valid_from": 1, "valid_until": 100},
                    {
                        "id": "n2",
                        "body": "Bob is an engineer at Acme",
                        "scope": "s1",
                        "valid_from": 1,
                        "valid_until": 100,
                        "properties": {"role": "engineer"},
                    },
                    {
                        "id": "n3",
                        "body": "Carol is an engineer in other scope",
                        "scope": "s2",
                        "valid_from": 1,
                        "valid_until": 100,
                        "properties": {"role": "engineer"},
                    },
                    {
                        "id": "n4",
                        "body": "Dave is a manager at Acme",
                        "scope": "s1",
                        "valid_from": 1,
                        "valid_until": 100,
                        "properties": {"role": "manager"},
                    },
                ],
                "edges": [
                    {"from": "n1", "to": "n2", "kind": "relates", "properties": {"weight": 10}},
                    {"from": "n1", "to": "n3", "kind": "relates", "properties": {"weight": 10}},
                    {"from": "n1", "to": "n4", "kind": "relates", "properties": {"weight": 1}},
                ],
            }
        )
        + "\n",
        encoding="utf-8",
    )
    queries.write_text(
        json.dumps(
            [
                {
                    "id": "q1",
                    "text": "Who is an engineer connected to Alice?",
                    "seed_ids": ["n1"],
                    "hops": 1,
                    "scope": "s1",
                    "as_of": 10,
                    "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
                    "target_predicates": [{"key": "role", "op": "eq", "value": "engineer"}],
                }
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    gold.write_text(
        json.dumps({"q1": {"evidence_ids": ["n2"], "path": ["n1", "n2"]}}) + "\n",
        encoding="utf-8",
    )
    return {"corpus": corpus, "queries": queries, "gold": gold}


def test_uniform_rates_and_summary_cost_fallback(tmp_path: Path) -> None:
    assert _common._INPUT_USD_PER_1M == pytest.approx(2.50)
    assert _common._OUTPUT_USD_PER_1M == pytest.approx(10.00)

    summary = tmp_path / "summary.json"
    summary.write_text(json.dumps({"cost_usd": 1.25}) + "\n", encoding="utf-8")
    retrieval_result = {
        "metrics": {"recall_at_5": 0.9},
        "source": {"locator": str(summary)},
    }
    assert competitive_runner.resolve_spent_usd(retrieval_result) == pytest.approx(1.25)
    assert competitive_product._resolve_spent_usd(retrieval_result) == pytest.approx(1.25)

    # Blocked result with summary.json still meters cost_usd; malformed JSON fails closed
    blocked_result = {
        "status": "blocked",
        "metrics": {},
        "source": {"locator": str(summary)},
    }
    assert competitive_runner.resolve_spent_usd(blocked_result) == pytest.approx(1.25)
    bad_summary = tmp_path / "bad_summary.json"
    bad_summary.write_text("{not valid json", encoding="utf-8")
    with pytest.raises(ValueError, match="malformed summary JSON"):
        competitive_runner.resolve_spent_usd({"metrics": {}, "source": {"locator": str(bad_summary)}})


def test_naive_rag_scope_isolation_and_per_class_summary(tmp_path: Path) -> None:
    inputs = _write_track2_scoped_fixture(tmp_path)
    q_list = json.loads(inputs["queries"].read_text(encoding="utf-8"))
    q_list[1]["as_of"] = 100
    inputs["queries"].write_text(json.dumps(q_list) + "\n", encoding="utf-8")
    art = tmp_path / "art"
    art.mkdir()
    res = naive_rag_track2.run(
        _track2_definition("naive-scope", {"embedder": "deterministic"}),
        inputs,
        art,
        context={"budget": {"dry_run": True, "cap_usd": 5.0}},
    )
    assert res["status"] == "complete"
    summary = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    assert "per_class" in summary
    assert set(summary["per_class"]) == {"factoid", "temporal"}
    for cls_stats in summary["per_class"].values():
        assert {
            "count",
            "recall",
            "accuracy",
            "temporal_accuracy",
            "p50_ms",
            "cost_per_verified_answer",
        }.issubset(cls_stats)

    # Check checkpoint payload for q1 only cited d_alpha (never d_beta)
    ckpt = _common.CheckpointStore(art / "checkpoints")
    q1_entry = ckpt.get("q1")
    assert q1_entry is not None
    assert "d_beta" not in json.dumps(q1_entry["payload"])


def test_fathomdb_track2_dense_projection_as_of_and_drain_timeout(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inputs = _write_track2_scoped_fixture(tmp_path)
    q_list = json.loads(inputs["queries"].read_text(encoding="utf-8"))
    q_list[1]["as_of"] = 100
    inputs["queries"].write_text(json.dumps(q_list) + "\n", encoding="utf-8")
    art = tmp_path / "art"
    art.mkdir()
    captured: dict[str, Any] = {"drain_timeouts": [], "views": [], "projections": []}

    class FakeSearchRes:
        results: list[Any] = []

    class FakeEngine:
        def configure_projections(self, specs: list[Any]) -> None:
            captured["projections"].extend(specs)

        def write(self, rows: list[dict[str, Any]]) -> None:
            pass

        def drain(self, timeout_s: float = 30.0) -> None:
            captured["drain_timeouts"].append(timeout_s)

        def search(self, query: str, **kwargs: Any) -> FakeSearchRes:
            captured["views"].append(kwargs.get("view"))
            return FakeSearchRes()

        def close(self) -> None:
            pass

    monkeypatch.setattr(fathomdb_track2.Engine, "open", staticmethod(lambda *a, **k: FakeEngine()))
    monkeypatch.setattr(
        fathomdb_track2,
        "prepare_test_database",
        lambda *a, **k: types.SimpleNamespace(
            database_path=art / "db",
            doctor_path=inputs["corpus"],
            config_path=inputs["queries"],
        ),
    )
    res = fathomdb_track2.run(
        _track2_definition("fathom-t2", {"embedder": "default", "embed_device": "cpu"}),
        inputs,
        art,
        context={"budget": {"dry_run": True, "cap_usd": 5.0}},
    )
    assert res["status"] == "complete"
    assert any(getattr(p, "name", None) == "dense" and getattr(p, "vector", False) for p in captured["projections"])
    assert captured["drain_timeouts"] and captured["drain_timeouts"][0] >= 120.0
    assert any(v is not None and getattr(v, "valid_as_of", None) == 100 for v in captured["views"])
    summary = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    assert "per_class" in summary


def test_graphiti_live_wiring_resume_marker_and_circuit_breaker(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inputs = _write_track2_scoped_fixture(tmp_path)
    q_list = json.loads(inputs["queries"].read_text(encoding="utf-8"))
    q_list[1]["as_of"] = 100
    inputs["queries"].write_text(json.dumps(q_list) + "\n", encoding="utf-8")
    art = tmp_path / "art"
    art.mkdir()
    calls: dict[str, Any] = {"add_episode": 0, "falkor_db": None, "cross_encoder": None, "model": None}

    fake_redislite = types.ModuleType("redislite")
    fake_async_mod = types.ModuleType("redislite.async_falkordb_client")

    class FakeAsyncFalkorDB:
        def __init__(self, dbfilename: str) -> None:
            calls["falkor_db"] = dbfilename

    fake_async_mod.AsyncFalkorDB = FakeAsyncFalkorDB  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "redislite", fake_redislite)
    monkeypatch.setitem(sys.modules, "redislite.async_falkordb_client", fake_async_mod)

    fake_graphiti = types.ModuleType("graphiti_core")
    fake_graphiti.__version__ = "0.11.0"  # type: ignore[attr-defined]

    class FakeGraphiti:
        def __init__(self, graph_driver: Any, llm_client: Any, embedder: Any, cross_encoder: Any = None) -> None:
            calls["cross_encoder"] = cross_encoder

        async def build_indices_and_constraints(self) -> None:
            pass

        async def add_episode(self, **kwargs: Any) -> None:
            calls["add_episode"] += 1
            await self.llm_client.generate_response("extract")

        async def search(self, query: str, **kwargs: Any) -> list[Any]:
            await self.cross_encoder.generate_response("rerank")
            return [types.SimpleNamespace(uuid="d_alpha", fact="cobalt batteries")]

        async def close(self) -> None:
            pass

    class FakeFakeGraphitiWithRefs(FakeGraphiti):
        def __init__(self, graph_driver: Any, llm_client: Any, embedder: Any, cross_encoder: Any = None) -> None:
            super().__init__(graph_driver, llm_client, embedder, cross_encoder)
            self.llm_client = llm_client
            self.cross_encoder = cross_encoder

    fake_graphiti.Graphiti = FakeFakeGraphitiWithRefs  # type: ignore[attr-defined]
    fake_driver_mod = types.ModuleType("graphiti_core.driver.falkordb_driver")
    fake_driver_mod.FalkorDriver = lambda falkor_db: ("driver", falkor_db)  # type: ignore[attr-defined]
    fake_emb_mod = types.ModuleType("graphiti_core.embedder.gemini")
    fake_emb_mod.GeminiEmbedder = lambda config: ("emb", config)  # type: ignore[attr-defined]
    fake_emb_mod.GeminiEmbedderConfig = lambda **kw: kw  # type: ignore[attr-defined]
    fake_llm_cfg_mod = types.ModuleType("graphiti_core.llm_client.config")
    fake_llm_cfg_mod.LLMConfig = lambda **kw: kw  # type: ignore[attr-defined]
    fake_llm_mod = types.ModuleType("graphiti_core.llm_client.gemini_client")

    class FakeGenResponseClient:
        def __init__(self, p_tok: int, c_tok: int) -> None:
            self._p_tok = p_tok
            self._c_tok = c_tok

        async def generate_response(self, *args: Any, **kwargs: Any) -> Any:
            return types.SimpleNamespace(
                usage_metadata=types.SimpleNamespace(
                    prompt_token_count=self._p_tok,
                    candidates_token_count=self._c_tok,
                )
            )

    def _fake_gemini_client(config: dict[str, Any]) -> Any:
        calls["model"] = config.get("model")
        return FakeGenResponseClient(400, 100)

    fake_llm_mod.GeminiClient = _fake_gemini_client  # type: ignore[attr-defined]
    fake_rerank_mod = types.ModuleType("graphiti_core.cross_encoder.gemini_reranker_client")
    fake_rerank_mod.GeminiRerankerClient = lambda config: FakeGenResponseClient(200, 50)  # type: ignore[attr-defined]

    monkeypatch.setitem(sys.modules, "graphiti_core", fake_graphiti)
    monkeypatch.setitem(sys.modules, "graphiti_core.driver.falkordb_driver", fake_driver_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core.embedder.gemini", fake_emb_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core.llm_client.config", fake_llm_cfg_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core.llm_client.gemini_client", fake_llm_mod)
    monkeypatch.setitem(sys.modules, "graphiti_core.cross_encoder.gemini_reranker_client", fake_rerank_mod)
    monkeypatch.setenv("GEMINI_API_KEY", "test-key")

    # Mock ReaderJudgeClient live calls to avoid real network while exercising live branch
    monkeypatch.setattr(
        _common.ReaderJudgeClient,
        "answer",
        lambda self, q, ev, item_id=None: {
            "answer": "cobalt batteries",
            "cited_ids": ["d_alpha"],
            "abstained": False,
            "cost_usd": 0.001,
            "prompt_tokens": 100,
            "completion_tokens": 20,
            "total_tokens": 120,
            "model": self.model,
            "dry_run": False,
        },
    )
    monkeypatch.setattr(
        _common.ReaderJudgeClient,
        "judge",
        lambda self, q, ans, gold, item_id=None, evidence=None, cited_ids=None: {
            "correct": True,
            "grounded": True,
            "attributed": True,
            "temporal_correct": True,
            "cost_usd": 0.001,
            "prompt_tokens": 100,
            "completion_tokens": 20,
            "total_tokens": 120,
            "model": self.model,
            "dry_run": False,
        },
    )

    ckpt_dir = art / "checkpoints"
    res1 = graphiti_track2.run(
        _track2_definition("graphiti-live"),
        inputs,
        art,
        context={
            "budget": {"dry_run": False, "cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen"},
            "checkpoint_root": str(ckpt_dir),
        },
    )
    assert res1["status"] == "complete"
    assert calls["model"] == "gemini-4-hydrogen"
    assert calls["cross_encoder"] is not None
    assert calls["falkor_db"] == str(ckpt_dir / "graphiti_falkordb.db")
    assert calls["add_episode"] == 2
    assert (ckpt_dir / "graphiti_ingest.done.json").is_file()
    summary1 = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    # 2 add_episode * (400, 100) + 2 search * (200, 50) = (1200, 300)
    assert summary1["internal_usage"]["prompt_tokens"] == 1200
    assert summary1["internal_usage"]["completion_tokens"] == 300

    # Resume run with a fresh artifact_root + shared checkpoint_root: should skip add_episode
    art_resume = tmp_path / "art_resume"
    art_resume.mkdir()
    res2 = graphiti_track2.run(
        _track2_definition("graphiti-live"),
        inputs,
        art_resume,
        context={
            "budget": {"dry_run": False, "cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen"},
            "checkpoint_root": str(ckpt_dir),
        },
    )
    assert res2["status"] == "complete"
    assert calls["add_episode"] == 2

    # Circuit breaker run with spent_usd > cap_usd -> returns status="blocked" with internal_usage
    art_blk = tmp_path / "art_blk"
    art_blk.mkdir()
    res_blk = graphiti_track2.run(
        _track2_definition("graphiti-blk"),
        inputs,
        art_blk,
        context={
            "budget": {"dry_run": False, "cap_usd": 0.0005, "reader_judge_model": "gemini-hydrogen"},
        },
    )
    assert res_blk["status"] == "blocked"
    assert res_blk["reason"] == "budget_exceeded"


    blk_summary = json.loads((art_blk / "summary.json").read_text(encoding="utf-8"))
    assert "internal_usage" in blk_summary
    assert "cost_usd" in blk_summary


def test_mem0_live_config_resume_marker_and_circuit_breaker(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inputs = _write_track2_scoped_fixture(tmp_path)
    q_list = json.loads(inputs["queries"].read_text(encoding="utf-8"))
    q_list[1]["as_of"] = 100
    inputs["queries"].write_text(json.dumps(q_list) + "\n", encoding="utf-8")
    art = tmp_path / "art"
    art.mkdir()
    calls: dict[str, Any] = {"cfg": None, "add": 0}

    fake_mem0 = types.ModuleType("mem0")
    fake_mem0.__version__ = "0.1.99"  # type: ignore[attr-defined]

    class FakeMem0LLM:
        def generate_response(self, *args: Any, **kwargs: Any) -> Any:
            return types.SimpleNamespace(
                usage_metadata=types.SimpleNamespace(
                    prompt_token_count=300,
                    candidates_token_count=80,
                )
            )

    class FakeMemory:
        def __init__(self) -> None:
            self.llm = FakeMem0LLM()

        @classmethod
        def from_config(cls, cfg: dict[str, Any]) -> "FakeMemory":
            calls["cfg"] = cfg
            return cls()

        def add(self, text: str, **kwargs: Any) -> dict[str, Any]:
            calls["add"] += 1
            self.llm.generate_response(text)
            return {}

        def search(self, query: str, **kwargs: Any) -> dict[str, Any]:
            return {"results": [{"id": "d_alpha", "memory": "cobalt batteries", "metadata": {"doc_id": "d_alpha"}}]}

    fake_mem0.Memory = FakeMemory  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "mem0", fake_mem0)
    monkeypatch.setenv("GEMINI_API_KEY", "test-key")
    monkeypatch.setattr(
        _common.ReaderJudgeClient,
        "answer",
        lambda self, q, ev, item_id=None: {
            "answer": "cobalt batteries",
            "cited_ids": ["d_alpha"],
            "abstained": False,
            "cost_usd": 0.001,
            "prompt_tokens": 50,
            "completion_tokens": 10,
            "total_tokens": 60,
            "model": self.model,
            "dry_run": False,
        },
    )
    monkeypatch.setattr(
        _common.ReaderJudgeClient,
        "judge",
        lambda self, q, ans, gold, item_id=None, evidence=None, cited_ids=None: {
            "correct": True,
            "grounded": True,
            "attributed": True,
            "temporal_correct": True,
            "cost_usd": 0.001,
            "prompt_tokens": 50,
            "completion_tokens": 10,
            "total_tokens": 60,
            "model": self.model,
            "dry_run": False,
        },
    )

    ckpt_dir = art / "checkpoints"
    res1 = mem0_track2.run(
        _track2_definition("mem0-live"),
        inputs,
        art,
        context={
            "budget": {"dry_run": False, "cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen"},
            "checkpoint_root": str(ckpt_dir),
        },
    )
    assert res1["status"] == "complete"
    assert calls["cfg"] is not None
    assert calls["cfg"]["vector_store"]["config"]["path"] == str(ckpt_dir / "mem0_qdrant")
    assert calls["add"] == 2
    assert (ckpt_dir / "mem0_ingest.done.json").is_file()
    summary1 = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    assert summary1["internal_usage"]["prompt_tokens"] == 600
    assert summary1["internal_usage"]["completion_tokens"] == 160

    # Resume with fresh artifact_root + shared checkpoint_root skips add
    art_resume = tmp_path / "art_mem0_resume"
    art_resume.mkdir()
    res2 = mem0_track2.run(
        _track2_definition("mem0-live"),
        inputs,
        art_resume,
        context={
            "budget": {"dry_run": False, "cap_usd": 5.0, "reader_judge_model": "gemini-hydrogen"},
            "checkpoint_root": str(ckpt_dir),
        },
    )
    assert res2["status"] == "complete"
    assert calls["add"] == 2

    # Circuit breaker
    art_blk = tmp_path / "art_blk"
    art_blk.mkdir()
    res_blk = mem0_track2.run(
        _track2_definition("mem0-blk"),
        inputs,
        art_blk,
        context={"budget": {"dry_run": False, "cap_usd": 0.0005, "reader_judge_model": "gemini-hydrogen"}},
    )
    assert res_blk["status"] == "blocked"
    assert res_blk["reason"] == "budget_exceeded"


    blk_summary = json.loads((art_blk / "summary.json").read_text(encoding="utf-8"))
    assert "internal_usage" in blk_summary
    assert "cost_usd" in blk_summary


def test_track3_predicates_scope_and_bm25_seeding(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inputs = _write_track3_pred_fixture(tmp_path)
    # Test stopword/BM25 seed selection helper on empty seed_ids
    nodes = json.loads(inputs["corpus"].read_text(encoding="utf-8"))["nodes"]
    selected = kuzu_track3.select_bm25_seeds(
        "Who is the engineer at Acme?", nodes, scope="s1", limit=2
    )
    assert "n3" not in selected
    assert "n2" in selected

    # Test fathomdb_track3 preserves properties and passes predicates
    art_f = tmp_path / "art_f"
    art_f.mkdir()
    doctor_stub = art_f / "doctor.json"
    doctor_stub.write_text("{}\n", encoding="utf-8")
    monkeypatch.setattr(
        fathomdb_track3,
        "prepare_test_database",
        lambda *a, **k: types.SimpleNamespace(
            database_path=art_f / "fathomdb.sqlite",
            doctor_path=doctor_stub,
            config_path=doctor_stub,
        ),
    )
    res_f = fathomdb_track3.run(
        {
            **_track2_definition("fathom-t3"),
            "scoreboard": "retrieval",
        },
        inputs,
        art_f,
        context={"budget": {"dry_run": True, "cap_usd": 5.0}},
    )
    assert res_f["status"] == "complete"
    assert res_f["metrics"]["scope_isolation_violations"] == 0.0
    assert res_f["metrics"]["recall_at_5"] == pytest.approx(1.0)

    # Test surrealdb_track3 if release binary exists
    driver_bin = surrealdb_track3.resolve_driver_binary(Path(__file__).resolve().parents[2])
    if driver_bin.is_file():
        art_s = tmp_path / "art_s"
        art_s.mkdir()
        res_s = surrealdb_track3.run(
            {
                **_track2_definition("surreal-t3"),
                "scoreboard": "retrieval",
            },
            inputs,
            art_s,
            context={"budget": {"dry_run": True, "cap_usd": 5.0}},
        )
        assert res_s["status"] == "complete"
        assert res_s["metrics"]["scope_isolation_violations"] == 0.0
        assert res_s["metrics"]["recall_at_5"] == pytest.approx(1.0)


def test_hipporag2_summary_timers_storage_and_circuit_breaker(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inputs = _write_track3_pred_fixture(tmp_path)
    art = tmp_path / "art_h"
    art.mkdir()

    fake_py = tmp_path / "fake_hipporag_py"
    fake_py.write_text("#!/bin/sh\n", encoding="utf-8")
    fake_py.chmod(0o755)
    monkeypatch.setattr(hipporag2_track3, "resolve_hipporag_python", lambda: fake_py)

    def _fake_subproc(*args: Any, **kwargs: Any) -> Any:
        # Simulate HippoRAG writing an index directory and reconciled spend ledger entry
        req = json.loads(kwargs["input"])
        idx_dir = Path(req["save_dir"])
        idx_dir.mkdir(parents=True, exist_ok=True)
        (idx_dir / "graph.bin").write_bytes(b"x" * 1024)
        ledger_path = Path(req["spend_ledger_path"])
        ledger_path.parent.mkdir(parents=True, exist_ok=True)
        with ledger_path.open("a", encoding="utf-8") as handle:
            handle.write(
                json.dumps(
                    {
                        "op_id": "fake-hipporag-op-1",
                        "state": "reconciled",
                        "stage": "hipporag2_llm",
                        "item_id": None,
                        "cost_usd": 0.0045,
                        "prompt_tokens": 1000,
                        "completion_tokens": 200,
                        "thoughts_tokens": 0,
                        "total_tokens": 1200,
                        "model": req.get("llm_model", "gemini-hydrogen"),
                    }
                )
                + "\n"
            )
        return types.SimpleNamespace(
            returncode=0,
            stderr="",
            stdout=json.dumps(
                {
                    "version": "2.0.0a4",
                    "dry_run": False,
                    "ingest_s": 0.42,
                    "query_latencies_ms": {"q1": 12.5},
                    "usage": {"prompt_tokens": 1000, "completion_tokens": 200},
                    "results": [
                        {
                            "id": "q1",
                            "retrieved_ids": ["n2"],
                            "raw_candidate_ids": ["n2"],
                            "post_filter_dropped_foreign_count": 0,
                            "unmappable_passage_count": 0,
                            "ambiguous_body_matches": 0,
                            "scope_observation_mode": "adapter_post_filtered",
                        }
                    ],
                }
            ),
        )

    monkeypatch.setattr(hipporag2_track3.subprocess, "run", _fake_subproc)
    res = hipporag2_track3.run(
        {
            **_track2_definition("hippo-t3"),
            "scoreboard": "retrieval",
        },
        inputs,
        art,
        context={"budget": {"dry_run": True, "cap_usd": 5.0}},
    )
    assert res["status"] == "complete"
    # Retrieval metrics stay strictly compliant (no extra keys in result["metrics"])
    assert "cost_usd" not in res["metrics"]
    summary = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    assert summary["ingest_s"] == pytest.approx(0.42)
    assert summary["latency_ms"] == pytest.approx(12.5)
    assert summary["storage_mib"] > 0.0
    # 1000 input * 2.50/1M + 200 output * 10.00/1M = 0.0025 + 0.002 = 0.0045
    assert summary["cost_usd"] == pytest.approx(0.0045)

    # Circuit breaker on hipporag2_track3
    art_blk = tmp_path / "art_h_blk"
    art_blk.mkdir()
    res_blk = hipporag2_track3.run(
        {
            **_track2_definition("hippo-t3-blk"),
            "scoreboard": "retrieval",
        },
        inputs,
        art_blk,
        context={"budget": {"dry_run": False, "cap_usd": 0.001, "reader_judge_model": "gemini-hydrogen"}},
    )
    assert res_blk["status"] == "blocked"
    assert res_blk["reason"] == "budget_exceeded"


def test_kuzu_multihop_target_predicate_and_single_file_size(tmp_path: Path) -> None:
    pytest.importorskip("kuzu")
    corpus = tmp_path / "graph.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(
        json.dumps(
            {
                "nodes": [
                    {"id": "m1", "body": "seed", "scope": "s1"},
                    {"id": "m2", "body": "mid1", "scope": "s1", "properties": {"role": "manager"}},
                    {"id": "m3", "body": "mid2", "scope": "s1", "properties": {"role": "analyst"}},
                    {"id": "m4", "body": "target", "scope": "s1", "properties": {"role": "engineer"}},
                ],
                "edges": [
                    {"from": "m1", "to": "m2", "kind": "relates", "properties": {"weight": 10}},
                    {"from": "m2", "to": "m3", "kind": "relates", "properties": {"weight": 10}},
                    {"from": "m3", "to": "m4", "kind": "relates", "properties": {"weight": 10}},
                ],
            }
        )
        + "\n",
        encoding="utf-8",
    )
    queries.write_text(
        json.dumps(
            [
                {
                    "id": "q_mh",
                    "text": "Who is an engineer 3 hops away?",
                    "seed_ids": ["m1"],
                    "hops": 3,
                    "scope": "s1",
                    "edge_predicates": [{"key": "weight", "op": "gte", "value": 5}],
                    "target_predicates": [{"key": "role", "op": "eq", "value": "engineer"}],
                }
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    gold.write_text(json.dumps({"q_mh": {"evidence_ids": ["m4"], "path": ["m1", "m4"]}}) + "\n", encoding="utf-8")
    art = tmp_path / "art_kuzu"
    art.mkdir()
    res = kuzu_track3.run(
        {**_track2_definition("kuzu-mh"), "scoreboard": "retrieval"},
        {"corpus": corpus, "queries": queries, "gold": gold},
        art,
        context={"budget": {"dry_run": True, "cap_usd": 5.0}},
    )
    assert res["status"] == "complete"
    assert res["metrics"]["recall_at_5"] == pytest.approx(1.0)
    summary = json.loads((art / "summary.json").read_text(encoding="utf-8"))
    assert summary["storage_mib"] > 0.0


def test_hipporag2_bridge_scope_and_in_loop_circuit_breaker(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inputs = _write_track3_pred_fixture(tmp_path)
    art = tmp_path / "art_bridge"
    art.mkdir()
    # Provide a fake hipporag module inside a temp dir on sys.path for the real _BRIDGE_SCRIPT
    fake_pkg = tmp_path / "fake_site"
    fake_pkg.mkdir()
    (fake_pkg / "hipporag.py").write_text(
        "import types\n"
        "class HippoRAG:\n"
        "    def __init__(self, save_dir, **kwargs):\n"
        "        self.save_dir = save_dir\n"
        "        self.llm_model = types.SimpleNamespace(\n"
        "            llm_config=types.SimpleNamespace(generate_params={}),\n"
        "            openai_client=types.SimpleNamespace(\n"
        "                chat=types.SimpleNamespace(\n"
        "                    completions=types.SimpleNamespace(create=self._create)\n"
        "                )\n"
        "            ),\n"
        "        )\n"
        "    def _create(self, *args, **kwargs):\n"
        "        return types.SimpleNamespace(usage=types.SimpleNamespace(prompt_tokens=100000, completion_tokens=50000))\n"
        "    def index(self, docs):\n"
        "        from pathlib import Path\n"
        "        Path(self.save_dir).mkdir(parents=True, exist_ok=True)\n"
        "        (Path(self.save_dir) / 'graph.bin').write_bytes(b'abc')\n"
        "        self.llm_model.openai_client.chat.completions.create()\n"
        "    def retrieve(self, queries, num_to_retrieve=10):\n"
        "        return [types.SimpleNamespace(docs=['Bob is an engineer at Acme', 'Carol is an engineer in other scope'])]\n",
        encoding="utf-8",
    )
    monkeypatch.setenv("GEMINI_API_KEY", "test-key")
    monkeypatch.setenv("PYTHONPATH", str(fake_pkg))
    # Run the bridge script directly via python subprocess to verify scope filtering and in-loop breaker
    import subprocess

    # 1. Scope filtering with sufficient cap
    proc_ok = subprocess.run(
        [sys.executable, "-c", hipporag2_track3._BRIDGE_SCRIPT],
        input=json.dumps(
            {
                "nodes": json.loads(inputs["corpus"].read_text(encoding="utf-8"))["nodes"],
                "edges": [],
                "queries": json.loads(inputs["queries"].read_text(encoding="utf-8")),
                "dry_run": False,
                "top_k": 5,
                "save_dir": str(art / "hipporag_index"),
                "cap_usd": 5.0,
                "spent_usd": 0.0,
            }
        ),
        text=True,
        capture_output=True,
        check=True,
    )
    out_ok = json.loads(proc_ok.stdout)
    assert out_ok["blocked"] is False
    assert out_ok["results"][0]["retrieved_ids"] == ["n2"]

    # 2. In-loop circuit breaker when cap_usd is tiny (preserves hipporag_index)
    proc_blk = subprocess.run(
        [sys.executable, "-c", hipporag2_track3._BRIDGE_SCRIPT],
        input=json.dumps(
            {
                "nodes": json.loads(inputs["corpus"].read_text(encoding="utf-8"))["nodes"],
                "edges": [],
                "queries": json.loads(inputs["queries"].read_text(encoding="utf-8")),
                "dry_run": False,
                "top_k": 5,
                "save_dir": str(art / "hipporag_index_blk"),
                "cap_usd": 0.01,
                "spent_usd": 0.0,
            }
        ),
        text=True,
        capture_output=True,
        check=True,
    )
    out_blk = json.loads(proc_blk.stdout)
    assert out_blk["blocked"] is True
    assert (art / "hipporag_index_blk" / "graph.bin").is_file()


def test_track2_abstain_f1_and_budget_exceeded_blocked(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    inputs = _write_track2_scoped_fixture(tmp_path)
    gold = json.loads(inputs["gold"].read_text(encoding="utf-8"))
    gold["q1"] = {"answer": "cobalt batteries", "abstain": True, "evidence_ids": ["d_alpha"]}
    gold["q2"] = {"answer": "January 2024", "abstain": True, "evidence_ids": ["d_alpha"]}
    inputs["gold"].write_text(json.dumps(gold) + "\n", encoding="utf-8")

    monkeypatch.setattr(
        _common.ReaderJudgeClient,
        "answer",
        lambda self, q, ev, item_id=None: {
            "answer": "INSUFFICIENT_EVIDENCE",
            "cited_ids": [],
            "abstained": True,
            "cost_usd": 0.0,
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "total_tokens": 0,
            "model": self.model,
            "dry_run": True,
        },
    )
    art = tmp_path / "art_abstain"
    art.mkdir()
    res = naive_rag_track2.run(
        _track2_definition("naive-abstain", {"embedder": "deterministic"}),
        inputs,
        art,
        context={"budget": {"dry_run": True, "cap_usd": 5.0}},
    )
    assert res["status"] == "complete"
    assert res["metrics"]["f1"] == pytest.approx(1.0)

    # BudgetExceededError emits status="blocked" in naive_rag_track2
    def _raise_budget(*args: Any, **kwargs: Any) -> Any:
        raise _common.BudgetExceededError("cap reached")

    monkeypatch.setattr(_common.ReaderJudgeClient, "answer", _raise_budget)
    art_blk = tmp_path / "art_naive_blk"
    art_blk.mkdir()
    res_blk = naive_rag_track2.run(
        _track2_definition("naive-blk", {"embedder": "deterministic"}),
        inputs,
        art_blk,
        context={"budget": {"dry_run": True, "cap_usd": 5.0}},
    )
    assert res_blk["status"] == "blocked"
    assert res_blk["reason"] == "budget_exceeded"
