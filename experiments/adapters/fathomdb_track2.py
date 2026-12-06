"""Track 2 FathomDB adapter (competitive.adapter.v1)."""

from __future__ import annotations

import hashlib
import json
import os
import re
import time
from pathlib import Path
from typing import Any

import fathomdb
from fathomdb import Engine

from experiments import _lib
from experiments.adapters import _common
from experiments.adapters.naive_rag_track2 import (
    _aggregate_answer_metrics,
    _hardware,
    _normalize_corpus,
    _normalize_gold,
    _normalize_queries,
    _token_f1,
)
from experiments.fathomdb_test_setup import prepare_test_database


def _digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _safe_test_id(case_id: str) -> str:
    cleaned = re.sub(r"[^a-z0-9-]+", "-", case_id.lower()).strip("-")
    return cleaned or "fathomdb-track2"


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 2 LoCoMo / LongMemEval benchmark against a fresh FathomDB instance."""
    if definition["scoreboard"] != "answer":
        raise ValueError("fathomdb_track2 only supports scoreboard='answer'")
    ctx = context if context is not None else json.loads(os.environ.get("FATHOMDB_ADAPTER_CONTEXT", "{}"))
    budget = ctx.get("budget")
    client = _common.ReaderJudgeClient(budget)
    ckpt_root = ctx.get("checkpoint_root") or (Path(artifact_root) / "checkpoints")
    store = _common.CheckpointStore(ckpt_root)

    settings = definition["settings"]
    if "fathomdb_bin" in settings:
        raise ValueError("fathomdb_bin must not be placed in safe settings")
    fathomdb_bin = str(ctx.get("fathomdb_bin") or os.environ.get("FATHOMDB_BIN") or "fathomdb")

    workload = definition["workload"]
    measurement = definition["measurement"]
    top_k = int(workload["top_k"])
    embed_device = str(settings.get("embed_device", "cpu"))
    rerank_device = str(settings.get("rerank_device", "cpu"))
    embedder = str(settings.get("embedder", "none"))
    check_reranker = bool(settings.get("check_reranker", rerank_device != "cpu"))
    use_graph_arm = bool(settings.get("use_graph_arm", False))
    rerank_depth = int(settings.get("rerank_depth", 0))

    prepared = prepare_test_database(
        artifact_root,
        test_id=_safe_test_id(definition["case_id"]),
        embed_device=embed_device,
        rerank_device=rerank_device,
        embedder=embedder,
        warm_cache=(embedder == "default"),
        check_reranker=check_reranker,
        fathomdb_bin=fathomdb_bin,
    )

    docs = _normalize_corpus(inputs["corpus"], inputs.get("sessions"))
    queries = _normalize_queries(inputs["queries"])
    gold_map = _normalize_gold(inputs["gold"])

    engine = Engine.open(
        str(prepared.database_path),
        use_default_embedder=(embedder == "default"),
    )
    item_results: list[dict[str, Any]] = []
    resumed_count = 0
    executed_count = 0
    try:
        rows = [
            {
                "kind": "doc",
                "body": doc["body"],
                "logical_id": doc["id"],
                "source_id": f"track2:{doc['id']}",
            }
            for doc in docs
        ]
        if rows:
            engine.write(rows)
            engine.drain(timeout_s=30)

        for rep in range(int(measurement["repetitions"])):
            for q in queries:
                item_id = f"{q['id']}@r{rep}" if int(measurement["repetitions"]) > 1 else q["id"]
                if store.is_done(item_id):
                    entry = store.get(item_id)
                    assert entry is not None
                    item_results.append(dict(entry["payload"]))
                    resumed_count += 1
                    continue

                t0 = time.perf_counter_ns()
                search_res = engine.search(
                    q["text"],
                    limit=top_k,
                    use_graph_arm=use_graph_arm,
                    rerank_depth=rerank_depth,
                )
                evidence = [
                    {
                        "id": getattr(hit, "logical_id", None) or getattr(hit, "id", f"hit-{idx}"),
                        "body": getattr(hit, "body", "") or getattr(hit, "snippet", ""),
                    }
                    for idx, hit in enumerate(search_res.results)
                ]

                t_ans_start = time.perf_counter_ns()
                ans = client.answer(q["text"], evidence, item_id=item_id)
                answer_ms = (time.perf_counter_ns() - t_ans_start) / 1_000_000.0

                gold_entry = gold_map.get(q["id"], {})
                gold_text = str(gold_entry.get("answer", ""))
                t_judge_start = time.perf_counter_ns()
                judged = client.judge(q["text"], ans["answer"], gold_entry, item_id=item_id)
                judge_ms = (time.perf_counter_ns() - t_judge_start) / 1_000_000.0
                total_ms = (time.perf_counter_ns() - t0) / 1_000_000.0

                f1 = (
                    1.0
                    if (ans["abstained"] and gold_text.strip() in {"", "INSUFFICIENT_EVIDENCE", "ABSTAIN"})
                    else _token_f1(ans["answer"], gold_text)
                )
                payload = {
                    "item_id": item_id,
                    "category": q.get("category", "factoid"),
                    "answer": ans["answer"],
                    "cited_ids": ans["cited_ids"],
                    "abstained": ans["abstained"],
                    "correct": bool(judged["correct"]),
                    "f1": f1,
                    "grounded": bool(judged["grounded"]),
                    "attributed": bool(judged["attributed"]),
                    "temporal_correct": bool(judged["temporal_correct"]),
                    "answer_ms": answer_ms,
                    "judge_ms": judge_ms,
                    "total_ms": total_ms,
                }
                store.record(
                    item_id,
                    payload,
                    cost_usd=float(ans["cost_usd"]) + float(judged["cost_usd"]),
                    prompt_tokens=int(ans["prompt_tokens"]) + int(judged["prompt_tokens"]),
                    completion_tokens=int(ans["completion_tokens"]) + int(judged["completion_tokens"]),
                    tool_calls=1,
                )
                item_results.append(payload)
                executed_count += 1
    finally:
        engine.close()

    totals = store.totals()
    metrics = _aggregate_answer_metrics(item_results, totals)
    summary_path = Path(artifact_root) / "summary.json"
    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track2-detail.v1",
                "adapter": "fathomdb_track2",
                "fathomdb_version": fathomdb.__version__,
                "doctor_sha256": _digest(prepared.doctor_path),
                "config_sha256_setup": _digest(prepared.config_path),
                "dry_run": client.dry_run,
                "resumed_items": resumed_count,
                "executed_items": executed_count,
                "peak_rss_mib": _common.peak_rss_mib(),
                "totals": totals,
                "metrics": metrics,
            },
            indent=2,
            allow_nan=False,
        )
        + "\n",
        encoding="utf-8",
    )
    return {
        "schema_version": "competitive.result.v1",
        "case_id": definition["case_id"],
        "config_sha256": _lib.config_sha256(definition),
        "status": "complete",
        "observed": {
            "product_version": definition["product"]["version"],
            **_hardware(),
            "settings": settings,
            "workload": workload,
            "measurement": measurement,
            "queries_completed": len(item_results),
            "errors": 0,
        },
        "metrics": metrics,
        "source": {
            "url": None,
            "locator": str(summary_path),
            "sha256": _digest(summary_path),
        },
        "comparability": "candidate_match",
        "reason": None,
    }
