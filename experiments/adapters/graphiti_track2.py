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
    _aggregate_per_class_metrics,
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


def _blocked_result(
    definition: dict[str, Any],
    summary_path: Path,
    reason: str = "budget_exceeded",
) -> dict[str, Any]:
    return {
        "schema_version": "competitive.result.v1",
        "case_id": definition["case_id"],
        "config_sha256": _lib.config_sha256(definition),
        "status": "blocked",
        "observed": None,
        "metrics": {},
        "source": {
            "url": None,
            "locator": str(summary_path),
            "sha256": _digest(summary_path),
        },
        "comparability": "context_only",
        "reason": reason,
    }


def _extract_llm_usage(llm_client: Any) -> tuple[int, int, float]:
    p_tok = int(getattr(llm_client, "prompt_tokens", 0) or 0)
    c_tok = int(getattr(llm_client, "completion_tokens", 0) or 0)
    cost = _common._compute_cost_usd(p_tok, c_tok)
    return p_tok, c_tok, cost


async def _run_graphiti_live(
    artifact_root: Path,
    docs: list[dict[str, Any]],
    queries: list[dict[str, Any]],
    *,
    top_k: int,
    group_id: str,
    model_name: str,
    embed_model: str,
    cap_usd: float,
    spent_usd: float,
) -> tuple[dict[str, list[dict[str, Any]]], dict[str, Any]]:
    from graphiti_core import Graphiti
    from graphiti_core.cross_encoder.gemini_reranker_client import GeminiRerankerClient
    from graphiti_core.driver.falkordb_driver import FalkorDriver
    from graphiti_core.embedder.gemini import GeminiEmbedder, GeminiEmbedderConfig
    from graphiti_core.llm_client.config import LLMConfig
    from graphiti_core.llm_client.gemini_client import GeminiClient
    from redislite.async_falkordb_client import AsyncFalkorDB

    api_key = os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY")
    if not api_key:
        raise RuntimeError("GEMINI_API_KEY must be set for live Graphiti runs")

    db_path = Path(artifact_root) / "graphiti_falkordb.db"
    ingest_marker = Path(artifact_root) / "graphiti_ingest.done.json"
    falkor_db = AsyncFalkorDB(dbfilename=str(db_path))
    driver = FalkorDriver(falkor_db=falkor_db)
    llm_cfg = LLMConfig(api_key=api_key, model=model_name)
    llm_client = GeminiClient(config=llm_cfg)
    embedder = GeminiEmbedder(
        config=GeminiEmbedderConfig(api_key=api_key, embedding_model=embed_model)
    )
    cross_encoder = GeminiRerankerClient(config=llm_cfg)
    graphiti = Graphiti(
        graph_driver=driver,
        llm_client=llm_client,
        embedder=embedder,
        cross_encoder=cross_encoder,
    )
    try:
        await graphiti.build_indices_and_constraints()
        if not ingest_marker.is_file():
            for doc in docs:
                _, _, internal_cost = _extract_llm_usage(llm_client)
                if spent_usd + internal_cost > cap_usd:
                    raise _common.BudgetExceededError(
                        f"Graphiti ingest spend {spent_usd + internal_cost:.6f} exceeds cap {cap_usd:.2f}"
                    )
                await graphiti.add_episode(
                    name=doc["id"],
                    episode_body=doc["body"],
                    source_description="track2",
                    reference_time=_parse_dt(doc.get("timestamp")),
                    group_id=str(doc.get("user_id") or group_id),
                )
            ingest_marker.write_text(
                json.dumps({"docs": len(docs)}, indent=2) + "\n", encoding="utf-8"
            )
        results: dict[str, list[dict[str, Any]]] = {}
        for q in queries:
            _, _, internal_cost = _extract_llm_usage(llm_client)
            if spent_usd + internal_cost > cap_usd:
                raise _common.BudgetExceededError(
                    f"Graphiti search spend {spent_usd + internal_cost:.6f} exceeds cap {cap_usd:.2f}"
                )
            gid = str(q.get("user_id") or group_id)
            edges = await graphiti.search(q["text"], group_ids=[gid], num_results=top_k)
            results[q["id"]] = [
                {
                    "id": str(getattr(edge, "uuid", f"edge-{idx}")),
                    "body": str(getattr(edge, "fact", "") or getattr(edge, "name", "")),
                }
                for idx, edge in enumerate(edges)
            ]
        p_tok, c_tok, internal_cost = _extract_llm_usage(llm_client)
        return results, {
            "prompt_tokens": p_tok,
            "completion_tokens": c_tok,
            "cost_usd": internal_cost,
        }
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
    internal_usage: dict[str, Any] = {"prompt_tokens": 0, "completion_tokens": 0, "cost_usd": 0.0}
    summary_path = Path(artifact_root) / "summary.json"
    summary_path.parent.mkdir(parents=True, exist_ok=True)
    embed_model = str(settings.get("embed_model", "gemini-embedding-001"))

    if client.dry_run:
        dry_episodes = [(doc, _deterministic_embed(doc["body"])) for doc in docs]
    else:
        pending_queries = [q for q in queries if not store.is_done(q["id"])]
        if pending_queries:
            try:
                live_hits, internal_usage = asyncio.run(
                    _run_graphiti_live(
                        artifact_root,
                        docs,
                        pending_queries,
                        top_k=top_k,
                        group_id=group_id,
                        model_name=client._api_model_name(),
                        embed_model=embed_model,
                        cap_usd=client.cap_usd,
                        spent_usd=float(store.totals().get("cost_usd", 0.0)),
                    )
                )
            except _common.BudgetExceededError as exc:
                totals = store.totals()
                summary_path.write_text(
                    json.dumps(
                        {
                            "schema_version": "competitive.track2-detail.v1",
                            "adapter": "graphiti_track2",
                            "graphiti_version": getattr(graphiti_mod, "__version__", "unknown"),
                            "dry_run": client.dry_run,
                            "blocked": True,
                            "reason": str(exc),
                            "totals": totals,
                        },
                        indent=2,
                        allow_nan=False,
                    )
                    + "\n",
                    encoding="utf-8",
                )
                return _blocked_result(definition, summary_path)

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

            if float(store.totals().get("cost_usd", 0.0)) + float(internal_usage["cost_usd"]) > client.cap_usd:
                totals = store.totals()
                summary_path.write_text(
                    json.dumps(
                        {
                            "schema_version": "competitive.track2-detail.v1",
                            "adapter": "graphiti_track2",
                            "graphiti_version": getattr(graphiti_mod, "__version__", "unknown"),
                            "dry_run": client.dry_run,
                            "blocked": True,
                            "reason": "budget_exceeded",
                            "totals": totals,
                        },
                        indent=2,
                        allow_nan=False,
                    )
                    + "\n",
                    encoding="utf-8",
                )
                return _blocked_result(definition, summary_path)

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

            try:
                t_ans_start = time.perf_counter_ns()
                ans = client.answer(q["text"], evidence, item_id=item_id)
                answer_ms = (time.perf_counter_ns() - t_ans_start) / 1_000_000.0

                gold_entry = gold_map.get(q["id"], {})
                gold_text = str(gold_entry.get("answer", ""))
                t_judge_start = time.perf_counter_ns()
                judged = client.judge(q["text"], ans["answer"], gold_entry, item_id=item_id)
                judge_ms = (time.perf_counter_ns() - t_judge_start) / 1_000_000.0
            except _common.BudgetExceededError as exc:
                totals = store.totals()
                summary_path.write_text(
                    json.dumps(
                        {
                            "schema_version": "competitive.track2-detail.v1",
                            "adapter": "graphiti_track2",
                            "graphiti_version": getattr(graphiti_mod, "__version__", "unknown"),
                            "dry_run": client.dry_run,
                            "blocked": True,
                            "reason": str(exc),
                            "totals": totals,
                        },
                        indent=2,
                        allow_nan=False,
                    )
                    + "\n",
                    encoding="utf-8",
                )
                return _blocked_result(definition, summary_path)
            total_ms = (time.perf_counter_ns() - t0) / 1_000_000.0

            f1 = (
                1.0
                if (ans["abstained"] and gold_text.strip() in {"", "INSUFFICIENT_EVIDENCE", "ABSTAIN"})
                else _token_f1(ans["answer"], gold_text)
            )
            expected_ids = [str(x) for x in (gold_entry.get("evidence_ids") or [])]
            retrieved_ids = [str(ev["id"]) for ev in evidence]
            recall = (
                1.0
                if (not expected_ids or set(expected_ids).issubset(set(retrieved_ids)))
                else len(set(expected_ids) & set(retrieved_ids)) / len(set(expected_ids))
            )
            item_cost = float(ans["cost_usd"]) + float(judged["cost_usd"])
            payload = {
                "item_id": item_id,
                "category": q.get("category", "factoid"),
                "answer": ans["answer"],
                "cited_ids": ans["cited_ids"],
                "abstained": ans["abstained"],
                "correct": bool(judged["correct"]),
                "f1": f1,
                "recall": recall,
                "grounded": bool(judged["grounded"]),
                "attributed": bool(judged["attributed"]),
                "temporal_correct": bool(judged["temporal_correct"]),
                "cost_usd": item_cost,
                "answer_ms": answer_ms,
                "judge_ms": judge_ms,
                "total_ms": total_ms,
            }
            store.record(
                item_id,
                payload,
                cost_usd=item_cost,
                prompt_tokens=int(ans["prompt_tokens"]) + int(judged["prompt_tokens"]),
                completion_tokens=int(ans["completion_tokens"]) + int(judged["completion_tokens"]),
                tool_calls=1,
            )
            item_results.append(payload)
            executed_count += 1

    totals = store.totals()
    totals["cost_usd"] = float(totals["cost_usd"]) + float(internal_usage["cost_usd"])
    totals["prompt_tokens"] = int(totals["prompt_tokens"]) + int(internal_usage["prompt_tokens"])
    totals["completion_tokens"] = int(totals["completion_tokens"]) + int(internal_usage["completion_tokens"])
    totals["total_tokens"] = int(totals["prompt_tokens"]) + int(totals["completion_tokens"])
    if float(totals["cost_usd"]) > client.cap_usd:
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track2-detail.v1",
                    "adapter": "graphiti_track2",
                    "graphiti_version": getattr(graphiti_mod, "__version__", "unknown"),
                    "dry_run": client.dry_run,
                    "blocked": True,
                    "reason": "budget_exceeded",
                    "totals": totals,
                },
                indent=2,
                allow_nan=False,
            )
            + "\n",
            encoding="utf-8",
        )
        return _blocked_result(definition, summary_path)

    metrics = _common.filter_output_metrics(_aggregate_answer_metrics(item_results, totals), ctx)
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
                "internal_usage": internal_usage,
                "totals": totals,
                "metrics": metrics,
                "per_class": _aggregate_per_class_metrics(item_results),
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
