"""Track 2 FathomDB adapter (competitive.adapter.v1)."""

from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import time
from pathlib import Path
from typing import Any

import fathomdb
from fathomdb import Engine, ProjectionRole, ProjectionSpec, PropertyPredicate, ReadView, SearchFilter

from experiments import _lib
from experiments.adapters import _common
from experiments.adapters.naive_rag_track2 import (
    _aggregate_answer_metrics,
    _aggregate_per_class_metrics,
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
    store = _common.CheckpointStore(
        ckpt_root,
        identity=_common.build_checkpoint_identity(
            adapter="fathomdb_track2",
            definition=definition,
            inputs=inputs,
            model=client.model,
            dry_run=client.dry_run,
        ),
    )
    client.attach_checkpoint_store(store)

    settings = definition["settings"]
    if "fathomdb_bin" in settings:
        raise ValueError("fathomdb_bin must not be placed in safe settings")
    fathomdb_bin = str(
        ctx.get("fathomdb_bin")
        or os.environ.get("FATHOMDB_BIN")
        or shutil.which("fathomdb")
        or "fathomdb"
    )

    workload = definition["workload"]
    measurement = definition["measurement"]
    top_k = int(workload["top_k"])
    embed_device = str(settings.get("embed_device", "cpu"))
    rerank_device = str(settings.get("rerank_device", "cpu"))
    embedder = str(settings.get("embedder", "none"))
    check_reranker = bool(settings.get("check_reranker", rerank_device != "cpu"))
    use_graph_arm = bool(settings.get("use_graph_arm", False))
    rerank_depth = int(settings.get("rerank_depth", 0))
    drain_timeout_s = max(120.0, float(settings.get("drain_timeout_s", 120.0)))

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
        projections = [ProjectionSpec(name="scope", roles=frozenset({"filterable"}))]
        if embedder == "default":
            projections.append(
                ProjectionSpec(
                    name="dense",
                    roles=frozenset({ProjectionRole.SEARCHABLE}),
                    vector=True,
                )
            )
        engine.configure_projections(projections)
        rows: list[dict[str, Any]] = []
        for doc in docs:
            row: dict[str, Any] = {
                "kind": "doc",
                "body": doc["body"],
                "logical_id": doc["id"],
                "source_id": f"track2:{doc['id']}",
            }
            props: dict[str, Any] = {}
            scope_val = doc.get("scope") or doc.get("user_id")
            if scope_val is not None:
                props["scope"] = str(scope_val)
            if doc.get("timestamp") is not None:
                props["timestamp"] = str(doc["timestamp"])
            if props:
                row["properties"] = props
            rows.append(row)
        if rows:
            engine.write(rows)
            engine.drain(timeout_s=drain_timeout_s)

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
                q_scope = q.get("scope") or q.get("user_id")
                search_filter = (
                    SearchFilter(
                        property_predicates=[
                            PropertyPredicate(key="scope", op="eq", value=str(q_scope))
                        ]
                    )
                    if q_scope is not None
                    else None
                )
                raw_as_of = q.get("as_of")
                as_of_int = (
                    int(raw_as_of)
                    if isinstance(raw_as_of, int) and not isinstance(raw_as_of, bool)
                    else None
                )
                search_kwargs: dict[str, Any] = {
                    "filter": search_filter,
                    "limit": top_k,
                    "use_graph_arm": use_graph_arm,
                    "rerank_depth": rerank_depth,
                }
                if as_of_int is not None:
                    search_kwargs["view"] = ReadView(valid_as_of=as_of_int)
                search_res = engine.search(q["text"], **search_kwargs)
                evidence: list[dict[str, Any]] = []
                for idx, hit in enumerate(search_res.results):
                    hit_id = getattr(hit, "logical_id", None)
                    if hit_id is None:
                        raw_id = getattr(hit, "id", None)
                        if raw_id is not None and hasattr(raw_id, "value"):
                            hit_id = str(getattr(raw_id, "value"))
                        elif raw_id is not None:
                            hit_id = str(raw_id)
                        else:
                            hit_id = f"hit-{idx}"
                    evidence.append(
                        {
                            "id": str(hit_id),
                            "body": getattr(hit, "body", "") or getattr(hit, "snippet", ""),
                        }
                    )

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
                except (_common.BudgetExceededError, _common.UnboundedSpendingError) as exc:
                    store.reload_spend_ledger()
                    totals = store.totals()
                    blocked_reason = _common.blocked_reason_for_spend_error(exc)
                    summary_path = Path(artifact_root) / "summary.json"
                    summary_path.parent.mkdir(parents=True, exist_ok=True)
                    summary_path.write_text(
                        json.dumps(
                            {
                                "schema_version": "competitive.track2-detail.v1",
                                "adapter": "fathomdb_track2",
                                "fathomdb_version": fathomdb.__version__,
                                "dry_run": client.dry_run,
                                "blocked": True,
                                "reason": blocked_reason,
                                "detail": str(exc),
                                "cost_usd": float(totals.get("cost_usd", 0.0)),
                                "totals": totals,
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
                        "status": "blocked",
                        "observed": None,
                        "metrics": {},
                        "source": {
                            "url": None,
                            "locator": str(summary_path),
                            "sha256": _digest(summary_path),
                        },
                        "comparability": "context_only",
                        "reason": blocked_reason,
                    }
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
                    "judge_methodology": judged.get("judge_methodology"),
                    "evidence_supplied": judged.get("evidence_supplied"),
                    "cited_ids_supplied": judged.get("cited_ids_supplied"),
                    "dry_run_heuristic": judged.get("dry_run_heuristic"),
                    "evidence_item_count": judged.get("evidence_item_count"),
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
    finally:
        engine.close()

    totals = store.totals()
    metrics = _common.filter_output_metrics(_aggregate_answer_metrics(item_results, totals), ctx)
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
                **_common.summarize_judge_methodology(item_results, dry_run=client.dry_run),
                "resumed_items": resumed_count,
                "executed_items": executed_count,
                "peak_rss_mib": _common.peak_rss_mib(),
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
