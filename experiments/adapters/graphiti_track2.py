"""Track 2 Graphiti adapter using graphiti-core[falkordblite,google-genai] (competitive.adapter.v1)."""

from __future__ import annotations

import asyncio
import functools
import hashlib
import inspect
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


def _extract_usage_counts(response: Any) -> tuple[int, int]:
    if response is None:
        return 0, 0
    meta = getattr(response, "usage_metadata", None)
    if meta is None and isinstance(response, dict):
        meta = response.get("usage_metadata") or response.get("usage")
    if meta is None:
        meta = getattr(response, "usage", None)
    if meta is None:
        return 0, 0
    if isinstance(meta, dict):
        p = int(
            meta.get("prompt_token_count")
            or meta.get("prompt_tokens")
            or meta.get("input_tokens")
            or 0
        )
        c = int(
            meta.get("candidates_token_count")
            or meta.get("completion_tokens")
            or meta.get("output_tokens")
            or 0
        )
        return p, c
    p = int(
        getattr(meta, "prompt_token_count", None)
        or getattr(meta, "prompt_tokens", None)
        or getattr(meta, "input_tokens", None)
        or 0
    )
    c = int(
        getattr(meta, "candidates_token_count", None)
        or getattr(meta, "completion_tokens", None)
        or getattr(meta, "output_tokens", None)
        or 0
    )
    return p, c


def _wrap_graphiti_usage(target: Any, internal_tokens: dict[str, int]) -> None:
    if target is None:
        return
    client = getattr(target, "client", None)
    if client is not None:
        aio_models = getattr(getattr(client, "aio", None), "models", None)
        orig_aio_gen = getattr(aio_models, "generate_content", None)
        if callable(orig_aio_gen) and not getattr(orig_aio_gen, "_fathomdb_wrapped", False):

            @functools.wraps(orig_aio_gen)
            async def _wrapped_aio_gen(*args: Any, **kwargs: Any) -> Any:
                resp = await orig_aio_gen(*args, **kwargs)
                p, c = _extract_usage_counts(resp)
                internal_tokens["prompt_tokens"] += p
                internal_tokens["completion_tokens"] += c
                return resp

            _wrapped_aio_gen._fathomdb_wrapped = True  # type: ignore[attr-defined]
            aio_models.generate_content = _wrapped_aio_gen

        sync_models = getattr(client, "models", None)
        orig_sync_gen = getattr(sync_models, "generate_content", None)
        if callable(orig_sync_gen) and not getattr(orig_sync_gen, "_fathomdb_wrapped", False):

            @functools.wraps(orig_sync_gen)
            def _wrapped_sync_gen(*args: Any, **kwargs: Any) -> Any:
                resp = orig_sync_gen(*args, **kwargs)
                p, c = _extract_usage_counts(resp)
                internal_tokens["prompt_tokens"] += p
                internal_tokens["completion_tokens"] += c
                return resp

            _wrapped_sync_gen._fathomdb_wrapped = True  # type: ignore[attr-defined]
            sync_models.generate_content = _wrapped_sync_gen

    orig_gen_resp = getattr(target, "generate_response", None)
    if callable(orig_gen_resp) and not getattr(orig_gen_resp, "_fathomdb_wrapped", False):
        if inspect.iscoroutinefunction(orig_gen_resp):

            @functools.wraps(orig_gen_resp)
            async def _wrapped_async_gen_resp(*args: Any, **kwargs: Any) -> Any:
                before = (internal_tokens["prompt_tokens"], internal_tokens["completion_tokens"])
                resp = await orig_gen_resp(*args, **kwargs)
                if (internal_tokens["prompt_tokens"], internal_tokens["completion_tokens"]) == before:
                    p, c = _extract_usage_counts(resp)
                    internal_tokens["prompt_tokens"] += p
                    internal_tokens["completion_tokens"] += c
                return resp

            _wrapped_async_gen_resp._fathomdb_wrapped = True  # type: ignore[attr-defined]
            target.generate_response = _wrapped_async_gen_resp
        else:

            @functools.wraps(orig_gen_resp)
            def _wrapped_sync_gen_resp(*args: Any, **kwargs: Any) -> Any:
                before = (internal_tokens["prompt_tokens"], internal_tokens["completion_tokens"])
                resp = orig_gen_resp(*args, **kwargs)
                if (internal_tokens["prompt_tokens"], internal_tokens["completion_tokens"]) == before:
                    p, c = _extract_usage_counts(resp)
                    internal_tokens["prompt_tokens"] += p
                    internal_tokens["completion_tokens"] += c
                return resp

            _wrapped_sync_gen_resp._fathomdb_wrapped = True  # type: ignore[attr-defined]
            target.generate_response = _wrapped_sync_gen_resp


def _extract_llm_usage(
    llm_client: Any,
    cross_encoder: Any = None,
    internal_tokens: dict[str, int] | None = None,
) -> tuple[int, int, float]:
    tok = internal_tokens or {}
    p_tok = (
        int(tok.get("prompt_tokens", 0) or 0)
        + int(getattr(llm_client, "prompt_tokens", 0) or 0)
        + int(getattr(cross_encoder, "prompt_tokens", 0) or 0)
    )
    c_tok = (
        int(tok.get("completion_tokens", 0) or 0)
        + int(getattr(llm_client, "completion_tokens", 0) or 0)
        + int(getattr(cross_encoder, "completion_tokens", 0) or 0)
    )
    cost = _common._compute_cost_usd(p_tok, c_tok)
    return p_tok, c_tok, cost


async def _run_graphiti_live(
    storage_root: Path,
    docs: list[dict[str, Any]],
    queries: list[dict[str, Any]],
    *,
    top_k: int,
    group_id: str,
    model_name: str,
    embed_model: str,
    cap_usd: float,
    spent_usd: float,
    internal_usage: dict[str, Any],
) -> dict[str, list[dict[str, Any]]]:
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

    Path(storage_root).mkdir(parents=True, exist_ok=True)
    db_path = Path(storage_root) / "graphiti_falkordb.db"
    ingest_marker = Path(storage_root) / "graphiti_ingest.done.json"
    falkor_db = AsyncFalkorDB(dbfilename=str(db_path))
    driver = FalkorDriver(falkor_db=falkor_db)
    llm_cfg = LLMConfig(api_key=api_key, model=model_name)
    llm_client = GeminiClient(config=llm_cfg)
    embedder = GeminiEmbedder(
        config=GeminiEmbedderConfig(api_key=api_key, embedding_model=embed_model)
    )
    cross_encoder = GeminiRerankerClient(config=llm_cfg)
    internal_tokens: dict[str, int] = {"prompt_tokens": 0, "completion_tokens": 0}
    _wrap_graphiti_usage(llm_client, internal_tokens)
    _wrap_graphiti_usage(cross_encoder, internal_tokens)

    def _sync_usage() -> float:
        p_tok, c_tok, icost = _extract_llm_usage(llm_client, cross_encoder, internal_tokens)
        internal_usage["prompt_tokens"] = p_tok
        internal_usage["completion_tokens"] = c_tok
        internal_usage["cost_usd"] = icost
        return icost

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
                internal_cost = _sync_usage()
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
            _sync_usage()
            ingest_marker.write_text(
                json.dumps({"docs": len(docs)}, indent=2) + "\n", encoding="utf-8"
            )
        results: dict[str, list[dict[str, Any]]] = {}
        for q in queries:
            internal_cost = _sync_usage()
            if spent_usd + internal_cost > cap_usd:
                raise _common.BudgetExceededError(
                    f"Graphiti search spend {spent_usd + internal_cost:.6f} exceeds cap {cap_usd:.2f}"
                )
            gid = str(q.get("user_id") or group_id)
            edges = await graphiti.search(q["text"], group_ids=[gid], num_results=top_k)
            _sync_usage()
            hit_list: list[dict[str, Any]] = []
            for idx, edge in enumerate(edges):
                edge_meta = getattr(edge, "metadata", None) or getattr(edge, "attributes", None)
                meta_doc_id = edge_meta.get("doc_id") if isinstance(edge_meta, dict) else None
                edge_episodes = getattr(edge, "episodes", None)
                ep_id = (
                    edge_episodes[0]
                    if isinstance(edge_episodes, (list, tuple)) and edge_episodes
                    else None
                )
                doc_id = (
                    meta_doc_id
                    or getattr(edge, "doc_id", None)
                    or ep_id
                    or getattr(edge, "name", None)
                    or getattr(edge, "uuid", None)
                    or f"edge-{idx}"
                )
                item: dict[str, Any] = {
                    "id": str(doc_id),
                    "body": str(getattr(edge, "fact", "") or getattr(edge, "name", "")),
                }
                edge_uuid = getattr(edge, "uuid", None)
                if edge_uuid is not None:
                    item["edge_uuid"] = str(edge_uuid)
                edge_gid = getattr(edge, "group_id", None)
                if edge_gid is not None:
                    item["group_id"] = str(edge_gid)
                hit_list.append(item)
            results[q["id"]] = hit_list
        _sync_usage()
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
    storage_root = Path(ctx["checkpoint_root"]) if ctx.get("checkpoint_root") else Path(artifact_root)
    store = _common.CheckpointStore(
        ckpt_root,
        identity=_common.build_checkpoint_identity(
            adapter="graphiti_track2",
            definition=definition,
            inputs=inputs,
            model=client.model,
            dry_run=client.dry_run,
        ),
    )
    client.attach_checkpoint_store(store)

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

    def _write_blocked_summary(
        reason: str,
        totals: dict[str, float | int],
        *,
        merge_internal: bool = True,
    ) -> dict[str, Any]:
        merged = dict(totals)
        if merge_internal:
            merged["cost_usd"] = float(merged.get("cost_usd", 0.0)) + float(
                internal_usage.get("cost_usd", 0.0)
            )
            merged["prompt_tokens"] = int(merged.get("prompt_tokens", 0)) + int(
                internal_usage.get("prompt_tokens", 0)
            )
            merged["completion_tokens"] = int(merged.get("completion_tokens", 0)) + int(
                internal_usage.get("completion_tokens", 0)
            )
            merged["total_tokens"] = int(merged["prompt_tokens"]) + int(
                merged["completion_tokens"]
            )
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track2-detail.v1",
                    "adapter": "graphiti_track2",
                    "graphiti_version": getattr(graphiti_mod, "__version__", "unknown"),
                    "dry_run": client.dry_run,
                    "blocked": True,
                    "reason": reason,
                    "cost_usd": float(merged.get("cost_usd", 0.0)),
                    "internal_usage": internal_usage,
                    "totals": merged,
                },
                indent=2,
                allow_nan=False,
            )
            + "\n",
            encoding="utf-8",
        )
        return _blocked_result(definition, summary_path)

    reps = int(measurement["repetitions"])
    if client.dry_run:
        dry_episodes = [(doc, _deterministic_embed(doc["body"])) for doc in docs]
    else:
        pending_qids = {
            q["id"]
            for rep in range(reps)
            for q in queries
            if not store.is_done(f"{q['id']}@r{rep}" if reps > 1 else q["id"])
        }
        pending_queries = [q for q in queries if q["id"] in pending_qids]
        if pending_queries:
            try:
                live_hits = asyncio.run(
                    _run_graphiti_live(
                        storage_root,
                        docs,
                        pending_queries,
                        top_k=top_k,
                        group_id=group_id,
                        model_name=client._api_model_name(),
                        embed_model=embed_model,
                        cap_usd=client.cap_usd,
                        spent_usd=float(store.totals().get("cost_usd", 0.0)),
                        internal_usage=internal_usage,
                    )
                )
            except _common.BudgetExceededError as exc:
                return _write_blocked_summary(str(exc), store.totals())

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
                return _write_blocked_summary("budget_exceeded", store.totals())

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
                judged = client.judge(
                    q["text"],
                    ans["answer"],
                    gold_entry,
                    item_id=item_id,
                    evidence=evidence,
                    cited_ids=ans["cited_ids"],
                )
                judge_ms = (time.perf_counter_ns() - t_judge_start) / 1_000_000.0
            except _common.BudgetExceededError as exc:
                return _write_blocked_summary(str(exc), store.totals())
            total_ms = (time.perf_counter_ns() - t0) / 1_000_000.0

            f1 = (
                1.0
                if (
                    ans["abstained"]
                    and (
                        bool(gold_entry.get("abstain"))
                        or gold_text.strip() in {"", "INSUFFICIENT_EVIDENCE", "ABSTAIN"}
                    )
                )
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
        return _write_blocked_summary("budget_exceeded", totals, merge_internal=False)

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
