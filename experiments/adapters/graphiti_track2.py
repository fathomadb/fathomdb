"""Track 2 Graphiti adapter using graphiti-core[falkordblite,google-genai] (competitive.adapter.v1)."""

from __future__ import annotations

import asyncio
import hashlib
import json
import os
import time
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from experiments import _lib
from experiments.adapters import _common
from experiments.adapters.naive_rag_track2 import (
    _aggregate_answer_metrics,
    _cosine,
    _deterministic_embed,
    _hardware,
    _normalize_corpus,
    _normalize_gold,
    _normalize_queries,
    _token_f1,
)


def _digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _import_graphiti() -> Any:
    import graphiti_core

    return graphiti_core


def _parse_dt(value: Any) -> datetime:
    if isinstance(value, str) and value.strip():
        try:
            parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
            return parsed if parsed.tzinfo is not None else parsed.replace(tzinfo=UTC)
        except ValueError:
            pass
    return datetime.now(UTC)


async def _run_graphiti_live(
    artifact_root: Path,
    docs: list[dict[str, Any]],
    queries: list[dict[str, Any]],
    *,
    top_k: int,
    group_id: str,
    model_name: str,
) -> dict[str, list[dict[str, Any]]]:
    from graphiti_core import Graphiti
    from graphiti_core.driver.falkordb_driver import FalkorDriver
    from graphiti_core.embedder.gemini import GeminiEmbedder, GeminiEmbedderConfig
    from graphiti_core.llm_client.config import LLMConfig
    from graphiti_core.llm_client.gemini_client import GeminiClient

    db_path = Path(artifact_root) / "graphiti_falkordb.db"
    driver = FalkorDriver(host="localhost", port=6379, database=str(db_path))
    llm_client = GeminiClient(config=LLMConfig(model=model_name))
    embedder = GeminiEmbedder(config=GeminiEmbedderConfig())
    graphiti = Graphiti(graph_driver=driver, llm_client=llm_client, embedder=embedder)
    try:
        await graphiti.build_indices_and_constraints()
        for doc in docs:
            await graphiti.add_episode(
                name=doc["id"],
                episode_body=doc["body"],
                source_description="track2",
                reference_time=_parse_dt(doc.get("timestamp")),
                group_id=str(doc.get("user_id") or group_id),
            )
        results: dict[str, list[dict[str, Any]]] = {}
        for q in queries:
            gid = str(q.get("user_id") or group_id)
            edges = await graphiti.search(q["text"], group_ids=[gid], num_results=top_k)
            results[q["id"]] = [
                {
                    "id": str(getattr(edge, "uuid", f"edge-{idx}")),
                    "body": str(getattr(edge, "fact", "") or getattr(edge, "name", "")),
                }
                for idx, edge in enumerate(edges)
            ]
        return results
    finally:
        await graphiti.close()


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 2 LoCoMo / LongMemEval benchmark against Graphiti."""
    if definition["scoreboard"] != "answer":
        raise ValueError("graphiti_track2 only supports scoreboard='answer'")
    graphiti_mod = _import_graphiti()
    ctx = context if context is not None else json.loads(os.environ.get("FATHOMDB_ADAPTER_CONTEXT", "{}"))
    budget = ctx.get("budget")
    client = _common.ReaderJudgeClient(budget)
    ckpt_root = ctx.get("checkpoint_root") or (Path(artifact_root) / "checkpoints")
    store = _common.CheckpointStore(ckpt_root)

    settings = definition["settings"]
    workload = definition["workload"]
    measurement = definition["measurement"]
    top_k = int(workload["top_k"])
    min_score = float(settings.get("min_score", 0.05))
    group_id = str(settings.get("group_id", "track2-group"))

    docs = _normalize_corpus(inputs["corpus"], inputs.get("sessions"))
    queries = _normalize_queries(inputs["queries"])
    gold_map = _normalize_gold(inputs["gold"])

    dry_episodes: list[tuple[dict[str, Any], list[float]]] = []
    live_hits: dict[str, list[dict[str, Any]]] = {}
    if client.dry_run:
        dry_episodes = [(doc, _deterministic_embed(doc["body"])) for doc in docs]
    else:
        pending_queries = [q for q in queries if not store.is_done(q["id"])]
        if pending_queries:
            live_hits = asyncio.run(
                _run_graphiti_live(
                    artifact_root,
                    docs,
                    pending_queries,
                    top_k=top_k,
                    group_id=group_id,
                    model_name=client.model,
                )
            )

    item_results: list[dict[str, Any]] = []
    resumed_count = 0
    executed_count = 0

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
            if client.dry_run:
                q_vec = _deterministic_embed(q["text"])
                as_of = q.get("as_of")
                candidates = [
                    (doc, vec)
                    for doc, vec in dry_episodes
                    if (as_of is None or not doc.get("timestamp") or str(doc["timestamp"]) <= str(as_of))
                ]
                scored = sorted(
                    ((_cosine(q_vec, vec), doc) for doc, vec in candidates),
                    key=lambda pair: pair[0],
                    reverse=True,
                )
                evidence = [doc for score, doc in scored[:top_k] if score >= min_score]
            else:
                evidence = live_hits.get(q["id"], [])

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

    totals = store.totals()
    metrics = _common.filter_output_metrics(_aggregate_answer_metrics(item_results, totals), ctx)
    summary_path = Path(artifact_root) / "summary.json"
    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track2-detail.v1",
                "adapter": "graphiti_track2",
                "graphiti_version": getattr(graphiti_mod, "__version__", "unknown"),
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
