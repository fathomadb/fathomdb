"""Track 2 Mem0 OSS adapter (competitive.adapter.v1)."""

from __future__ import annotations

import hashlib
import json
import os
import time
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


def _import_mem0() -> Any:
    import mem0

    return mem0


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


def _build_mem0_config(
    artifact_root: Path,
    settings: dict[str, Any],
    model_name: str,
    override: dict[str, Any] | None = None,
) -> dict[str, Any]:
    if isinstance(override, dict):
        cfg = json.loads(json.dumps(override))
    else:
        api_key = os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY")
        if not api_key:
            raise RuntimeError("GEMINI_API_KEY must be set for live Mem0 runs")
        embed_provider = str(settings.get("mem0_embed_provider", "huggingface"))
        if embed_provider == "huggingface":
            embed_model = str(settings.get("embed_model", "BAAI/bge-small-en-v1.5"))
            dims = int(settings.get("embedding_model_dims", 384))
            embedder_cfg = {
                "provider": "huggingface",
                "config": {"model": embed_model, "embedding_dims": dims},
            }
        else:
            embed_model = str(settings.get("embed_model", "models/text-embedding-004"))
            dims = int(settings.get("embedding_model_dims", 768))
            embedder_cfg = {
                "provider": "gemini",
                "config": {"model": embed_model, "api_key": api_key, "embedding_dims": dims},
            }
        cfg = {
            "llm": {
                "provider": "gemini",
                "config": {"model": model_name, "api_key": api_key, "temperature": 0.0},
            },
            "embedder": embedder_cfg,
            "vector_store": {
                "provider": "qdrant",
                "config": {
                    "collection_name": "mem0_track2",
                    "path": str(Path(artifact_root) / "mem0_qdrant"),
                    "embedding_model_dims": dims,
                },
            },
        }
    vs_cfg = cfg.setdefault("vector_store", {}).setdefault("config", {})
    vs_cfg.setdefault("path", str(Path(artifact_root) / "mem0_qdrant"))
    return cfg


def _extract_mem0_llm_usage(memory: Any) -> tuple[int, int, float]:
    llm = getattr(memory, "llm", None)
    p_tok = int(getattr(llm, "prompt_tokens", 0) or 0)
    c_tok = int(getattr(llm, "completion_tokens", 0) or 0)
    return p_tok, c_tok, _common._compute_cost_usd(p_tok, c_tok)


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 2 LoCoMo / LongMemEval benchmark against Mem0 OSS."""
    if definition["scoreboard"] != "answer":
        raise ValueError("mem0_track2 only supports scoreboard='answer'")
    mem0_mod = _import_mem0()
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
    default_user_id = str(settings.get("user_id", "track2-user"))

    docs = _normalize_corpus(inputs["corpus"], inputs.get("sessions"))
    queries = _normalize_queries(inputs["queries"])
    gold_map = _normalize_gold(inputs["gold"])

    memory: Any = None
    dry_index: list[tuple[dict[str, Any], list[float]]] = []
    summary_path = Path(artifact_root) / "summary.json"
    summary_path.parent.mkdir(parents=True, exist_ok=True)
    ingest_marker = Path(artifact_root) / "mem0_ingest.done.json"
    internal_usage: dict[str, Any] = {"prompt_tokens": 0, "completion_tokens": 0, "cost_usd": 0.0}

    def _write_blocked_summary(reason: str, totals: dict[str, float | int]) -> dict[str, Any]:
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track2-detail.v1",
                    "adapter": "mem0_track2",
                    "mem0_version": getattr(mem0_mod, "__version__", "unknown"),
                    "dry_run": client.dry_run,
                    "blocked": True,
                    "reason": reason,
                    "totals": totals,
                },
                indent=2,
                allow_nan=False,
            )
            + "\n",
            encoding="utf-8",
        )
        return _blocked_result(definition, summary_path)

    if client.dry_run:
        dry_index = [(doc, _deterministic_embed(doc["body"])) for doc in docs]
    else:
        pending_queries = [q for q in queries if not store.is_done(q["id"])]
        if pending_queries:
            mem0_cfg = _build_mem0_config(
                artifact_root,
                settings,
                client._api_model_name(),
                override=ctx.get("mem0_config"),
            )
            memory = mem0_mod.Memory.from_config(mem0_cfg)
            if not ingest_marker.is_file():
                for doc in docs:
                    p_tok, c_tok, icost = _extract_mem0_llm_usage(memory)
                    if float(store.totals().get("cost_usd", 0.0)) + icost > client.cap_usd:
                        return _write_blocked_summary("budget_exceeded", store.totals())
                    uid = str(doc.get("user_id") or default_user_id)
                    meta = {
                        "doc_id": doc["id"],
                        "session_id": doc.get("session_id"),
                        "timestamp": doc.get("timestamp"),
                    }
                    memory.add(doc["body"], user_id=uid, metadata=meta)
                ingest_marker.write_text(
                    json.dumps({"docs": len(docs)}, indent=2) + "\n", encoding="utf-8"
                )
            p_tok, c_tok, icost = _extract_mem0_llm_usage(memory)
            internal_usage = {
                "prompt_tokens": p_tok,
                "completion_tokens": c_tok,
                "cost_usd": icost,
            }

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

            if memory is not None:
                p_tok, c_tok, icost = _extract_mem0_llm_usage(memory)
                internal_usage = {
                    "prompt_tokens": p_tok,
                    "completion_tokens": c_tok,
                    "cost_usd": icost,
                }
            if float(store.totals().get("cost_usd", 0.0)) + float(internal_usage["cost_usd"]) > client.cap_usd:
                return _write_blocked_summary("budget_exceeded", store.totals())

            t0 = time.perf_counter_ns()
            uid = str(q.get("user_id") or default_user_id)
            if client.dry_run:
                q_vec = _deterministic_embed(q["text"])
                scoped = [
                    (doc, vec)
                    for doc, vec in dry_index
                    if doc.get("user_id") in {None, uid}
                ]
                scored = sorted(
                    ((_cosine(q_vec, vec), doc) for doc, vec in scoped),
                    key=lambda pair: pair[0],
                    reverse=True,
                )
                evidence = [doc for score, doc in scored[:top_k] if score >= min_score]
            else:
                raw_hits = memory.search(q["text"], user_id=uid, limit=top_k)
                hit_list = raw_hits.get("results", raw_hits) if isinstance(raw_hits, dict) else raw_hits
                evidence = [
                    {
                        "id": str(
                            (hit.get("metadata") or {}).get("doc_id")
                            or hit.get("id")
                            or f"mem0-{idx}"
                        ),
                        "body": str(hit.get("memory") or hit.get("text") or ""),
                    }
                    for idx, hit in enumerate(hit_list or [])
                    if isinstance(hit, dict)
                ]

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
                return _write_blocked_summary(str(exc), store.totals())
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
        return _write_blocked_summary("budget_exceeded", totals)

    metrics = _common.filter_output_metrics(_aggregate_answer_metrics(item_results, totals), ctx)
    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track2-detail.v1",
                "adapter": "mem0_track2",
                "mem0_version": getattr(mem0_mod, "__version__", "unknown"),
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
