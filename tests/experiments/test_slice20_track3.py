"""Tests for Slice 20 WS-4: Track 3 adapters and SurrealDB driver."""

from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import shutil
from datetime import UTC, datetime
from pathlib import Path

import pytest

from experiments import competitive_run, competitive_runner
from experiments.adapters import (
    fathomdb_track3,
    hipporag2_track3,
    kuzu_track3,
    surrealdb_track3,
)


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _write_track3_fixture(tmp_path: Path) -> tuple[Path, Path, Path, Path]:
    corpus = tmp_path / "corpus.json"
    edges = tmp_path / "edges.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"

    corpus.write_text(
        json.dumps(
            [
                {"id": "n1", "body": "alpha root", "valid_from": 1, "valid_until": 100, "scope": "s1"},
                {"id": "n2", "body": "beta hop1", "valid_from": 1, "valid_until": 50, "scope": "s1"},
                {"id": "n3", "body": "gamma hop2", "valid_from": 1, "valid_until": 100, "scope": "s1"},
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    edges.write_text(
        json.dumps(
            [
                {"from": "n1", "to": "n2", "kind": "relates", "valid_from": 1, "valid_until": 50},
                {"from": "n2", "to": "n3", "kind": "relates", "valid_from": 1, "valid_until": 100},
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
                    "text": "alpha root",
                    "seed_ids": ["n1"],
                    "hops": 2,
                    "as_of": 10,
                    "scope": "s1",
                }
            ]
        )
        + "\n",
        encoding="utf-8",
    )
    gold.write_text(
        json.dumps(
            {
                "q1": {
                    "answer": "gamma hop2",
                    "evidence_ids": ["n1", "n2", "n3"],
                    "path": ["n1", "n2", "n3"],
                    "abstain": False,
                }
            }
        )
        + "\n",
        encoding="utf-8",
    )
    return corpus, edges, queries, gold


def _make_v3_plan(
    tmp_path: Path,
    *,
    case_id: str,
    product_name: str,
    adapter_id: str,
    adapter_path: Path,
    corpus: Path,
    edges: Path,
    queries: Path,
    gold: Path,
    settings: dict[str, object],
) -> Path:
    plan_file = tmp_path / f"{case_id}.json"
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
                        "name": "track3-mini",
                        "corpus_sha256": _sha(corpus),
                        "queries_sha256": _sha(queries),
                        "items": 3,
                        "queries": 1,
                        "search_mode": "hybrid",
                        "top_k": 10,
                        "filter": "none",
                    },
                    "measurement": {
                        "boundary": "e2e",
                        "cache_state": "steady",
                        "concurrency": 1,
                        "repetitions": 1,
                        "seed": 7,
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
                    "corpus": {"path": str(corpus), "sha256": _sha(corpus)},
                    "edges": {"path": str(edges), "sha256": _sha(edges)},
                    "queries": {"path": str(queries), "sha256": _sha(queries)},
                    "gold": {"path": str(gold), "sha256": _sha(gold)},
                },
                "output": {
                    "schema_version": "competitive.result.v2",
                    "metrics": ["accuracy", "cost_usd", "temporal_correctness"],
                },
            }
        )
        + "\n",
        encoding="utf-8",
    )
    return plan_file


# ---------------------------------------------------------------------------
# Always-run unit tests (verify-fast safe)
# ---------------------------------------------------------------------------


def test_surrealdb_track3_binary_resolution_never_uses_driver_target(
    tmp_path: Path, monkeypatch
):
    monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
    default_bin = surrealdb_track3.resolve_driver_binary(cwd=tmp_path)
    assert default_bin == tmp_path / "target" / "release" / default_bin.name
    assert "experiments/comp_drivers/surrealdb/target" not in default_bin.as_posix()

    custom_target = tmp_path / "shared-target"
    monkeypatch.setenv("CARGO_TARGET_DIR", str(custom_target))
    env_bin = surrealdb_track3.resolve_driver_binary(cwd=tmp_path)
    assert env_bin == custom_target / "release" / env_bin.name
    assert "experiments/comp_drivers/surrealdb/target" not in env_bin.as_posix()


def test_hipporag2_track3_safe_settings_hygiene(monkeypatch):
    hipporag2_track3.validate_safe_hipporag_settings({"reader_threads": 1, "hops": 2})

    for bad in (
        {"hipporag_python": "/mnt/data/fathomdb-hipporag-venv/bin/python"},
        {"venv_path": "/mnt/data/fathomdb-hipporag-venv"},
        {"fathomdb_bin": "/usr/local/bin/fathomdb"},
        {"custom_path": "/opt/models/hipporag"},
    ):
        with pytest.raises(ValueError):
            hipporag2_track3.validate_safe_hipporag_settings(bad)

    monkeypatch.delenv("FATHOMDB_HIPPORAG_PYTHON", raising=False)
    assert hipporag2_track3.resolve_hipporag_python() == Path(
        "/mnt/data/fathomdb-hipporag-venv/bin/python"
    )
    monkeypatch.setenv("FATHOMDB_HIPPORAG_PYTHON", "/custom/venv/bin/python")
    assert hipporag2_track3.resolve_hipporag_python() == Path("/custom/venv/bin/python")


def test_fathomdb_track3_rejects_fathomdb_bin_in_settings(tmp_path: Path):
    corpus, edges, queries, gold = _write_track3_fixture(tmp_path)
    definition = {
        "case_id": "t3-bad-settings",
        "scoreboard": "answer",
        "settings": {"fathomdb_bin": "/tmp/fathomdb"},
        "workload": {"top_k": 10},
        "measurement": {"seed": 1},
        "target_hardware": {
            "cpu": "test",
            "cores": 4,
            "ram_gib": 16,
            "storage": "ssd",
            "gpu": "none",
        },
    }
    with pytest.raises(ValueError, match="fathomdb_bin"):
        fathomdb_track3.run(
            definition,
            {"corpus": corpus, "edges": edges, "queries": queries, "gold": gold},
            tmp_path / "out",
        )


def test_track3_hop_and_as_of_query_formatting():
    # FathomDB Track 3 diagnostic formatter (clamps hops to 1..3)
    assert fathomdb_track3._format_temporal_query("find x", 0, None) == "[hops=1] find x"
    assert fathomdb_track3._format_temporal_query("find x", 2, 42) == "[hops=2 as_of=42] find x"
    assert (
        fathomdb_track3._format_temporal_query("find x", 9, "2026-01-01T00:00:00Z")
        == "[hops=3 as_of=2026-01-01T00:00:00Z] find x"
    )

    # Kuzu Cypher 1-3 hop + as_of formatter
    cypher_1 = kuzu_track3.format_kuzu_traverse_cypher(1, has_as_of=False)
    assert "*1..1" in cypher_1 and "$as_of" not in cypher_1
    cypher_3_as_of = kuzu_track3.format_kuzu_traverse_cypher(5, has_as_of=True)
    assert "*1..3" in cypher_3_as_of and "$as_of" in cypher_3_as_of

    # SurrealDB graph-traverse payload formatter
    req = surrealdb_track3.format_surreal_traverse_request(
        ["n1"], hops=2, as_of=10, mode="world_time"
    )
    assert req == {
        "op": "graph-traverse",
        "seed_ids": ["n1"],
        "hops": 2,
        "mode": "world_time",
        "as_of": 10,
    }
    req_ver = surrealdb_track3.format_surreal_traverse_request(
        ["n1"], hops=9, version="2026-01-01T00:00:00Z", mode="transaction_time"
    )
    assert req_ver["hops"] == 3
    assert req_ver["mode"] == "transaction_time"
    assert req_ver["version"] == "2026-01-01T00:00:00Z"


# ---------------------------------------------------------------------------
# Gated $0 dry-run integration tests
# ---------------------------------------------------------------------------


def test_fathomdb_track3_dry_run(tmp_path: Path, monkeypatch):
    fathomdb_bin = os.environ.get("FATHOMDB_BIN") or shutil.which("fathomdb")
    if not fathomdb_bin:
        pytest.skip("fathomdb CLI binary not available on PATH")

    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus, edges, queries, gold = _write_track3_fixture(tmp_path)
    adapter_path = Path(fathomdb_track3.__file__).resolve()
    plan_file = _make_v3_plan(
        tmp_path,
        case_id="fathomdb-track3-dry",
        product_name="FathomDB",
        adapter_id="fathomdb-track3",
        adapter_path=adapter_path,
        corpus=corpus,
        edges=edges,
        queries=queries,
        gold=gold,
        settings={"embed_device": "cpu", "rerank_device": "cpu"},
    )
    out_dir = tmp_path / "out"
    receipts_dir = tmp_path / "receipts"
    ckpt_dir = tmp_path / "ckpts"
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        out_dir,
        receipts_dir,
        checkpoint_root=ckpt_dir,
        ts=datetime(2026, 12, 5, 14, 0, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    comp_res = rec["metrics"]["competitive_result"]
    assert comp_res["status"] == "complete"
    assert comp_res["metrics"]["cost_usd"] == 0.0
    assert (out_dir / "fathomdb-track3" / "fathomdb-doctor.v1.json").is_file()


def test_kuzu_track3_dry_run(tmp_path: Path, monkeypatch):
    if importlib.util.find_spec("kuzu") is None:
        pytest.skip("kuzu package not installed")

    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus, edges, queries, gold = _write_track3_fixture(tmp_path)
    adapter_path = Path(kuzu_track3.__file__).resolve()
    plan_file = _make_v3_plan(
        tmp_path,
        case_id="kuzu-track3-dry",
        product_name="Kuzu",
        adapter_id="kuzu-track3",
        adapter_path=adapter_path,
        corpus=corpus,
        edges=edges,
        queries=queries,
        gold=gold,
        settings={"reader_threads": 1},
    )
    out_dir = tmp_path / "out"
    receipts_dir = tmp_path / "receipts"
    ckpt_dir = tmp_path / "ckpts"
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        out_dir,
        receipts_dir,
        checkpoint_root=ckpt_dir,
        ts=datetime(2026, 12, 5, 14, 1, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    comp_res = rec["metrics"]["competitive_result"]
    assert comp_res["status"] == "complete"
    assert comp_res["metrics"]["cost_usd"] == 0.0


def test_surrealdb_track3_dry_run(tmp_path: Path, monkeypatch):
    driver_bin = surrealdb_track3.resolve_driver_binary()
    if not driver_bin.is_file():
        pytest.skip(f"comp-surrealdb-driver not built at {driver_bin}")

    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus, edges, queries, gold = _write_track3_fixture(tmp_path)
    adapter_path = Path(surrealdb_track3.__file__).resolve()
    plan_file = _make_v3_plan(
        tmp_path,
        case_id="surrealdb-track3-dry",
        product_name="SurrealDB",
        adapter_id="surrealdb-track3",
        adapter_path=adapter_path,
        corpus=corpus,
        edges=edges,
        queries=queries,
        gold=gold,
        settings={"kv_backend": "rocksdb"},
    )
    out_dir = tmp_path / "out"
    receipts_dir = tmp_path / "receipts"
    ckpt_dir = tmp_path / "ckpts"
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        out_dir,
        receipts_dir,
        checkpoint_root=ckpt_dir,
        ts=datetime(2026, 12, 5, 14, 2, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    comp_res = rec["metrics"]["competitive_result"]
    assert comp_res["status"] == "complete"
    assert comp_res["metrics"]["cost_usd"] == 0.0


def test_hipporag2_track3_dry_run(tmp_path: Path, monkeypatch):
    hipporag_py = hipporag2_track3.resolve_hipporag_python()
    if not hipporag_py.is_file():
        pytest.skip(f"HippoRAG2 isolated venv not provisioned at {hipporag_py}")

    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus, edges, queries, gold = _write_track3_fixture(tmp_path)
    adapter_path = Path(hipporag2_track3.__file__).resolve()
    plan_file = _make_v3_plan(
        tmp_path,
        case_id="hipporag2-track3-dry",
        product_name="HippoRAG2",
        adapter_id="hipporag2-track3",
        adapter_path=adapter_path,
        corpus=corpus,
        edges=edges,
        queries=queries,
        gold=gold,
        settings={"reader_threads": 1},
    )
    out_dir = tmp_path / "out"
    receipts_dir = tmp_path / "receipts"
    ckpt_dir = tmp_path / "ckpts"
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        out_dir,
        receipts_dir,
        checkpoint_root=ckpt_dir,
        ts=datetime(2026, 12, 5, 14, 3, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    comp_res = rec["metrics"]["competitive_result"]
    assert comp_res["status"] == "complete"
    assert comp_res["metrics"]["cost_usd"] == 0.0
    assert competitive_run.validate_result(
        json.loads(plan_file.read_text(encoding="utf-8"))["run"],
        json.loads((out_dir / "adapter-result.json").read_text(encoding="utf-8")),
    )


def test_fathomdb_track3_translates_edge_temporal_keys(tmp_path: Path, monkeypatch):
    corpus, edges, queries, gold = _write_track3_fixture(tmp_path)
    captured_rows: list[dict[str, object]] = []

    class _FakeExpanded:
        all_logical_ids = ["n1", "n2"]

    class _FakeEngine:
        def write(self, rows):
            captured_rows.extend(rows)

        def drain(self, timeout_s=30):
            return None

        def freeze_read_context(self, ctx):
            return ctx

        def search_expand_frozen(self, text, frozen, depth=1, limit=10):
            return _FakeExpanded()

        def close(self):
            return None

    class _FakePrepared:
        def __init__(self, root: Path):
            self.database_path = root / "fathomdb.sqlite"
            self.database_path.write_bytes(b"")
            self.doctor_path = root / "fathomdb-doctor.v1.json"
            self.doctor_path.write_text("{}\n", encoding="utf-8")

    monkeypatch.setattr(
        fathomdb_track3,
        "prepare_test_database",
        lambda root, **kwargs: _FakePrepared(Path(root)),
    )
    monkeypatch.setattr(fathomdb_track3.Engine, "open", staticmethod(lambda *a, **k: _FakeEngine()))

    out_dir = tmp_path / "out"
    out_dir.mkdir()
    definition = {
        "case_id": "t3-edge-temporal-keys",
        "scoreboard": "retrieval",
        "settings": {},
        "workload": {"top_k": 10},
        "measurement": {"seed": 1},
        "target_hardware": {
            "cpu": "test",
            "cores": 4,
            "ram_gib": 16,
            "storage": "ssd",
            "gpu": "none",
        },
    }
    fathomdb_track3.run(
        definition,
        {"corpus": corpus, "edges": edges, "queries": queries, "gold": gold},
        out_dir,
    )

    edge_rows = [r["edge"] for r in captured_rows if "edge" in r]
    assert len(edge_rows) == 2
    assert edge_rows[0]["t_valid"] == 1
    assert edge_rows[0]["t_invalid"] == 50
    assert "valid_from" not in edge_rows[0]
    assert "valid_until" not in edge_rows[0]

    # Live FathomDB check: as_of=60 excludes edge n1->n2 whose valid_until=50
    fathomdb_bin = os.environ.get("FATHOMDB_BIN") or shutil.which("fathomdb")
    if fathomdb_bin:
        monkeypatch.undo()
        queries_60 = tmp_path / "queries60.json"
        queries_60.write_text(
            json.dumps(
                [
                    {
                        "id": "q60",
                        "text": "alpha root",
                        "seed_ids": ["n1"],
                        "hops": 2,
                        "as_of": 60,
                        "scope": "s1",
                    }
                ]
            ),
            encoding="utf-8",
        )
        live_out = tmp_path / "live-out"
        live_out.mkdir()
        fathomdb_track3.run(
            definition,
            {"corpus": corpus, "edges": edges, "queries": queries_60, "gold": gold},
            live_out,
        )
        ckpt_line = (live_out / "checkpoints" / "checkpoints.jsonl").read_text(encoding="utf-8").strip()
        retrieved = json.loads(ckpt_line)["payload"]["retrieved_ids"]
        assert "n2" not in retrieved
