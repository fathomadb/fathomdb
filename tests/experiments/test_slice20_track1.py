"""Tests for Slice 20 WS-2 Track 1 adapters and $0 dry-run competitive_runner v3 flow."""

from __future__ import annotations

import hashlib
import json
import shutil
from datetime import UTC, datetime
from pathlib import Path

import pytest

from experiments import competitive_product, competitive_runner


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _write_track1_fixture(tmp_path: Path) -> tuple[Path, Path, Path]:
    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"

    corpus.write_text(
        json.dumps(
            [
                {
                    "id": "dc-01",
                    "body": "Design verification protocol requires traceability matrix approval before clinical release.",
                    "revision_id": "dc-01-r3",
                    "source_offset": 120,
                    "scope": "design-controls",
                    "kind": "requirement",
                },
                {
                    "id": "dc-02",
                    "body": "Design validation confirms medical device meets user needs in simulated clinical use.",
                    "revision_id": "dc-02-r1",
                    "source_offset": 40,
                    "scope": "design-controls",
                    "kind": "requirement",
                },
                {
                    "id": "nf-01",
                    "body": "Curcumin supplementation reduced inflammatory biomarkers in randomized controlled trials.",
                    "revision_id": "nf-01-r2",
                    "source_offset": 0,
                    "scope": "nfcorpus",
                    "kind": "abstract",
                },
                {
                    "id": "dc-leak",
                    "body": "Design verification protocol requires traceability matrix approval in restricted scope.",
                    "revision_id": "dc-leak-r1",
                    "source_offset": 12,
                    "scope": "restricted-scope",
                    "kind": "requirement",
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
                    "id": "q-dc",
                    "text": "design verification traceability matrix approval",
                    "scope": "design-controls",
                },
                {
                    "id": "q-nf",
                    "text": "curcumin inflammatory biomarkers randomized trials",
                    "scope": "nfcorpus",
                },
                {
                    "id": "q-abstain",
                    "text": "quantum superconducting flux capacitor calibration",
                    "scope": "design-controls",
                },
            ]
        )
        + "\n",
        encoding="utf-8",
    )

    gold.write_text(
        json.dumps(
            {
                "q-dc": {
                    "relevant_ids": ["dc-01"],
                    "cited_ids": ["dc-01"],
                    "answer": "Design verification protocol requires traceability matrix approval.",
                    "abstain": False,
                    "scope": "design-controls",
                },
                "q-nf": {
                    "relevant_ids": ["nf-01"],
                    "cited_ids": ["nf-01"],
                    "answer": "Curcumin reduced inflammatory biomarkers.",
                    "abstain": False,
                    "scope": "nfcorpus",
                },
                "q-abstain": {
                    "relevant_ids": [],
                    "cited_ids": [],
                    "answer": "INSUFFICIENT_EVIDENCE",
                    "abstain": True,
                    "scope": "design-controls",
                },
            }
        )
        + "\n",
        encoding="utf-8",
    )
    return corpus, queries, gold


def _write_v3_plan(
    tmp_path: Path,
    *,
    case_id: str,
    scoreboard: str,
    product_name: str,
    adapter_id: str,
    adapter_path: Path,
    search_mode: str,
    metrics: list[str],
    corpus: Path,
    queries: Path,
    gold: Path,
    settings: dict[str, object] | None = None,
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
                    "scoreboard": scoreboard,
                    "product": {
                        "name": product_name,
                        "version": "0.8.35",
                        "deployment": "embedded",
                    },
                    "evidence": {"kind": "local", "reference_url": None},
                    "workload": {
                        "name": "design-controls-nfcorpus-mini",
                        "corpus_sha256": _sha(corpus),
                        "queries_sha256": _sha(queries),
                        "items": 4,
                        "queries": 3,
                        "search_mode": search_mode,
                        "top_k": 5,
                        "filter": "scope",
                    },
                    "measurement": {
                        "boundary": "adapter run through materialized hits",
                        "cache_state": "steady",
                        "concurrency": 1,
                        "repetitions": 1,
                        "seed": 7,
                    },
                    "target_hardware": {
                        "cpu": "test-cpu",
                        "cores": 4,
                        "ram_gib": 16,
                        "storage": "ssd",
                        "gpu": "none",
                    },
                    "settings": settings or {"reader_threads": 1},
                },
                "adapter": {
                    "protocol": "competitive.adapter.v1",
                    "id": adapter_id,
                    "path": str(adapter_path.resolve()),
                    "sha256": _sha(adapter_path),
                    "timeout_s": 30,
                },
                "inputs": {
                    "corpus": {"path": str(corpus), "sha256": _sha(corpus)},
                    "queries": {"path": str(queries), "sha256": _sha(queries)},
                    "gold": {"path": str(gold), "sha256": _sha(gold)},
                },
                "output": {
                    "schema_version": "competitive.result.v2",
                    "metrics": metrics,
                },
            }
        )
        + "\n",
        encoding="utf-8",
    )
    return plan_file


RETRIEVAL_METRICS = [
    "recall_at_5",
    "recall_at_10",
    "ndcg_at_10",
    "mrr",
    "negative_abstention",
    "complete_support_at_10",
    "complete_evidence_recall",
    "exact_citation_accuracy",
    "abstention_precision",
    "abstention_recall",
    "abstention_f1",
    "scope_isolation_violations",
]

ANSWER_METRICS = [
    "accuracy",
    "f1",
    "grounded_rate",
    "attribution_rate",
    "cost_usd",
    "tokens_per_verified_answer",
    "tool_calls_per_verified_answer",
    "p50_ms",
    "p95_ms",
    "answer_ms",
    "judge_ms",
]


def test_sqlite_fts5_track1_end_to_end_dry_run(tmp_path: Path, monkeypatch):
    """Always-run verify-fast test: sqlite_fts5 through competitive_runner v3 ($0 dry_run)."""
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus, queries, gold = _write_track1_fixture(tmp_path)
    adapter_path = Path("experiments/adapters/sqlite_fts5.py").resolve()

    retrieval_plan = _write_v3_plan(
        tmp_path,
        case_id="track1-sqlite-fts5-retrieval",
        scoreboard="retrieval",
        product_name="SQLite-FTS5",
        adapter_id="sqlite-fts5",
        adapter_path=adapter_path,
        search_mode="fts",
        metrics=RETRIEVAL_METRICS,
        corpus=corpus,
        queries=queries,
        gold=gold,
    )
    out_ret = tmp_path / "out-retrieval"
    _, run_dir_ret = competitive_runner.run_experiment(
        retrieval_plan,
        out_ret,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 6, 4, 0, tzinfo=UTC),
    )
    rec_ret = json.loads((run_dir_ret / "record.json").read_text(encoding="utf-8"))
    res_ret = rec_ret["metrics"]["competitive_result"]
    assert res_ret["schema_version"] == "competitive.result.v2"
    assert res_ret["status"] == "complete"
    assert res_ret["metrics"]["scope_isolation_violations"] == 0
    assert res_ret["metrics"]["complete_evidence_recall"] == 1.0
    assert res_ret["metrics"]["abstention_f1"] == 1.0
    row_ret = competitive_product.validate_receipt(rec_ret, out_ret)
    assert row_ret["evidence_status"] == "verified_local"
    assert row_ret["comparability"] == "candidate_match"

    answer_plan = _write_v3_plan(
        tmp_path,
        case_id="track1-sqlite-fts5-answer",
        scoreboard="answer",
        product_name="SQLite-FTS5",
        adapter_id="sqlite-fts5",
        adapter_path=adapter_path,
        search_mode="fts",
        metrics=ANSWER_METRICS,
        corpus=corpus,
        queries=queries,
        gold=gold,
    )
    out_ans = tmp_path / "out-answer"
    _, run_dir_ans = competitive_runner.run_experiment(
        answer_plan,
        out_ans,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 6, 4, 5, tzinfo=UTC),
    )
    rec_ans = json.loads((run_dir_ans / "record.json").read_text(encoding="utf-8"))
    res_ans = rec_ans["metrics"]["competitive_result"]
    assert res_ans["schema_version"] == "competitive.result.v2"
    assert res_ans["status"] == "complete"
    assert res_ans["metrics"]["cost_usd"] == 0.0
    assert res_ans["metrics"]["accuracy"] == 1.0
    row_ans = competitive_product.validate_receipt(rec_ans, out_ans)
    assert row_ans["evidence_status"] == "verified_local"
    assert row_ans["comparability"] == "candidate_match"


def test_sqlite_vec_stack_track1_dry_run(tmp_path: Path, monkeypatch):
    """Gated test for sqlite_vec_stack hybrid RRF adapter."""
    pytest.importorskip("sqlite_vec")
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus, queries, gold = _write_track1_fixture(tmp_path)
    adapter_path = Path("experiments/adapters/sqlite_vec_stack.py").resolve()

    plan = _write_v3_plan(
        tmp_path,
        case_id="track1-sqlite-vec-hybrid",
        scoreboard="retrieval",
        product_name="SQLite-Vec-Stack",
        adapter_id="sqlite-vec-stack",
        adapter_path=adapter_path,
        search_mode="hybrid",
        metrics=RETRIEVAL_METRICS,
        corpus=corpus,
        queries=queries,
        gold=gold,
        settings={"rrf_k": 60},
    )
    out_dir = tmp_path / "out-sqlite-vec"
    _, run_dir = competitive_runner.run_experiment(
        plan,
        out_dir,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 6, 4, 10, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    res = rec["metrics"]["competitive_result"]
    assert res["status"] == "complete"
    assert res["metrics"]["scope_isolation_violations"] == 0
    summary_path = out_dir / "summary.json"
    assert _sha(summary_path) == res["source"]["sha256"]
    summary = json.loads(summary_path.read_text(encoding="utf-8"))
    assert summary["embed_mode"] == "deterministic_hash"
    assert summary["embed_dim"] == 384
    row = competitive_product.validate_receipt(rec, out_dir)
    assert row["evidence_status"] == "verified_local"


def test_lancedb_track1_dry_run(tmp_path: Path, monkeypatch):
    """Gated test for lancedb_track1 hybrid adapter."""
    pytest.importorskip("lancedb")
    pytest.importorskip("pyarrow")
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus, queries, gold = _write_track1_fixture(tmp_path)
    adapter_path = Path("experiments/adapters/lancedb_track1.py").resolve()

    plan = _write_v3_plan(
        tmp_path,
        case_id="track1-lancedb-hybrid",
        scoreboard="retrieval",
        product_name="LanceDB",
        adapter_id="lancedb-track1",
        adapter_path=adapter_path,
        search_mode="hybrid",
        metrics=RETRIEVAL_METRICS,
        corpus=corpus,
        queries=queries,
        gold=gold,
    )
    out_dir = tmp_path / "out-lancedb"
    _, run_dir = competitive_runner.run_experiment(
        plan,
        out_dir,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 6, 4, 15, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    res = rec["metrics"]["competitive_result"]
    assert res["status"] == "complete"
    assert res["metrics"]["scope_isolation_violations"] == 0
    summary_path = out_dir / "summary.json"
    assert _sha(summary_path) == res["source"]["sha256"]
    summary = json.loads(summary_path.read_text(encoding="utf-8"))
    assert summary["embed_mode"] == "deterministic_hash"
    assert summary["embed_dim"] == 384
    row = competitive_product.validate_receipt(rec, out_dir)
    assert row["evidence_status"] == "verified_local"


def test_fathomdb_track1_dry_run(tmp_path: Path, monkeypatch):
    """Gated test for fathomdb_track1 using prepare_test_database and resolve_evidence*."""
    if shutil.which("fathomdb") is None:
        pytest.skip("fathomdb CLI binary not on PATH")
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus, queries, gold = _write_track1_fixture(tmp_path)
    adapter_path = Path("experiments/adapters/fathomdb_track1.py").resolve()

    plan = _write_v3_plan(
        tmp_path,
        case_id="track1-fathomdb-fts",
        scoreboard="retrieval",
        product_name="FathomDB",
        adapter_id="fathomdb-track1",
        adapter_path=adapter_path,
        search_mode="fts",
        metrics=RETRIEVAL_METRICS,
        corpus=corpus,
        queries=queries,
        gold=gold,
        settings={"embed_device": "cpu", "rerank_device": "cpu", "resolve_evidence": True},
    )
    out_dir = tmp_path / "out-fathomdb"
    _, run_dir = competitive_runner.run_experiment(
        plan,
        out_dir,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 6, 4, 20, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    res = rec["metrics"]["competitive_result"]
    assert res["status"] == "complete"
    assert res["metrics"]["scope_isolation_violations"] == 0
    assert (out_dir / "fathomdb-track1" / "fathomdb-doctor.v1.json").is_file()
    summary_path = out_dir / "summary.json"
    assert _sha(summary_path) == res["source"]["sha256"]
    summary = json.loads(summary_path.read_text(encoding="utf-8"))
    assert summary["embed_mode"] == "none"
    assert summary["embed_dim"] is None
    row = competitive_product.validate_receipt(rec, out_dir)
    assert row["evidence_status"] == "verified_local"


def test_normalize_gold_beir_qrels_and_structured_non_regression():
    """Slice 10 WS-5: normalize_gold supports BEIR {doc_id: grade} dicts without breaking structured dicts."""
    from experiments.adapters import sqlite_fts5

    normalized = sqlite_fts5.normalize_gold(
        {
            "q-pos": {"MED-1": 2, "MED-2": 1.0, "MED-0": 0},
            "q-zero": {"MED-3": 0, "MED-4": 0.0},
            "q-empty": {},
            "q-structured": {
                "relevant_ids": ["dc-01"],
                "cited_ids": ["dc-01"],
                "answer": "Approved.",
                "abstain": False,
                "scope": "design-controls",
            },
            "q-abstain-flag": {"abstain": True},
        }
    )

    pos = normalized["q-pos"]
    assert pos["relevant_ids"] == ["MED-1", "MED-2"]
    assert pos["cited_ids"] == ["MED-1", "MED-2"]
    assert pos["relevance"] == {"MED-1": 2.0, "MED-2": 1.0}
    assert pos["abstain"] is False

    zero = normalized["q-zero"]
    assert zero["relevant_ids"] == []
    assert zero["cited_ids"] == []
    assert zero["relevance"] == {}
    assert zero["abstain"] is True

    empty = normalized["q-empty"]
    assert empty["relevant_ids"] == []
    assert empty["abstain"] is True

    structured = normalized["q-structured"]
    assert structured["relevant_ids"] == ["dc-01"]
    assert structured["cited_ids"] == ["dc-01"]
    assert structured["answer"] == "Approved."
    assert structured["abstain"] is False
    assert structured["scope"] == "design-controls"

    abstain_flag = normalized["q-abstain-flag"]
    assert abstain_flag["relevant_ids"] == []
    assert abstain_flag["abstain"] is True


def test_track1_vector_adapters_default_384d_and_parity_metadata():
    """Slice 10 WS-5: LanceDB/sqlite-vec default to 384-d parity and keep deterministic_embedding default at 64."""
    from experiments.adapters import fathomdb_track1, lancedb_track1, sqlite_fts5, sqlite_vec_stack

    assert len(sqlite_fts5.deterministic_embedding("hello world")) == 64
    assert lancedb_track1.DEFAULT_EMBED_DIM == 384
    assert sqlite_vec_stack.DEFAULT_EMBED_DIM == 384
    assert fathomdb_track1._embed_summary_fields("default") == {
        "embed_mode": "default_bge",
        "embed_dim": 384,
    }
    assert fathomdb_track1._embed_summary_fields("none") == {
        "embed_mode": "none",
        "embed_dim": None,
    }


def test_track1_vector_embed_mode_and_dim_validation():
    """Phase 1 review fix: mixed/query-unembedded detection and uniform precomputed dimension validation."""
    from experiments.adapters import sqlite_fts5

    # All precomputed (docs + vector queries)
    assert (
        sqlite_fts5.resolve_vector_embed_mode(
            corpus_has_precomputed=2,
            corpus_total=2,
            query_has_precomputed=3,
            query_total=3,
            search_mode="hybrid",
        )
        == "precomputed"
    )
    # Precomputed docs + unembedded vector queries => mixed (not falsely "precomputed")
    assert (
        sqlite_fts5.resolve_vector_embed_mode(
            corpus_has_precomputed=2,
            corpus_total=2,
            query_has_precomputed=0,
            query_total=3,
            search_mode="hybrid",
        )
        == "mixed"
    )
    # Partially precomputed corpus => mixed
    assert (
        sqlite_fts5.resolve_vector_embed_mode(
            corpus_has_precomputed=1,
            corpus_total=2,
            query_has_precomputed=0,
            query_total=1,
            search_mode="vector",
        )
        == "mixed"
    )
    # Unembedded docs + unembedded queries => deterministic_hash
    assert (
        sqlite_fts5.resolve_vector_embed_mode(
            corpus_has_precomputed=0,
            corpus_total=2,
            query_has_precomputed=0,
            query_total=2,
            search_mode="hybrid",
        )
        == "deterministic_hash"
    )
    # FTS mode ignores query vector absence when all docs are precomputed
    assert (
        sqlite_fts5.resolve_vector_embed_mode(
            corpus_has_precomputed=2,
            corpus_total=2,
            query_has_precomputed=0,
            query_total=2,
            search_mode="fts",
        )
        == "precomputed"
    )
    # Non-uniform precomputed dimensions raise ValueError
    with pytest.raises(ValueError, match="embedding dimension"):
        sqlite_fts5.validate_embedding_dim([{"embedding": [0.1, 0.2]}, {"embedding": [0.1, 0.2, 0.3]}], default_dim=384)
    assert sqlite_fts5.validate_embedding_dim([{"embedding": [0.1, 0.2]}, {"embedding": None}], default_dim=384) == 2
    assert sqlite_fts5.validate_embedding_dim([{"embedding": None}], default_dim=384) == 384
