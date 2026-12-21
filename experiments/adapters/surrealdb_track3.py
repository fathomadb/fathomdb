"""Track 3 graph + temporal competitive adapter for embedded SurrealDB."""

from __future__ import annotations

import hashlib
import json
import os
import statistics
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

from experiments import _lib
from experiments.adapters._common import (
    CheckpointStore,
    ReaderJudgeClient,
    abstention_f1,
    abstention_precision,
    abstention_recall,
    build_checkpoint_identity,
    complete_evidence_recall,
    complete_support_at_k,
    count_raw_scope_violations,
    exact_citation_accuracy,
    filter_output_metrics,
    historical_path_exact_match,
    ndcg_at_k,
    peak_rss_mib,
    recall_at_k,
    reciprocal_rank,
    token_f1,
)
from experiments.adapters.kuzu_track3 import select_bm25_seeds


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _percentile(sorted_values: list[float], fraction: float) -> float:
    if not sorted_values:
        return 0.0
    idx = max(0, min(len(sorted_values) - 1, int(len(sorted_values) * fraction + 0.999999) - 1))
    return float(sorted_values[idx])


def resolve_driver_binary(cwd: Path | None = None) -> Path:
    """Resolve ``comp-surrealdb-driver`` from ``${CARGO_TARGET_DIR:-$PWD/target}/release/``.

    Never resolves to ``experiments/comp_drivers/surrealdb/target/``.
    """
    exe_name = "comp-surrealdb-driver.exe" if sys.platform == "win32" else "comp-surrealdb-driver"
    cargo_target = os.environ.get("CARGO_TARGET_DIR")
    target_root = Path(cargo_target) if cargo_target else (cwd or Path.cwd()) / "target"
    return target_root / "release" / exe_name


def format_surreal_traverse_request(
    seed_ids: list[str],
    *,
    hops: int = 1,
    as_of: int | str | None = None,
    version: str | None = None,
    mode: str = "world_time",
    scope: str | None = None,
    edge_predicates: list[dict[str, Any]] | None = None,
    target_predicates: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """Build a Track 3 ``graph-traverse`` request payload for ``comp-surrealdb-driver``."""
    hop_clamped = max(1, min(3, int(hops)))
    req: dict[str, Any] = {
        "op": "graph-traverse",
        "seed_ids": list(seed_ids),
        "hops": hop_clamped,
        "mode": mode,
    }
    if as_of is not None:
        req["as_of"] = as_of
    if version is not None:
        req["version"] = version
    if scope is not None:
        req["scope"] = scope
    if edge_predicates:
        req["edge_predicates"] = list(edge_predicates)
    if target_predicates:
        req["target_predicates"] = list(target_predicates)
    return req


def _load_graph_inputs(
    inputs: dict[str, Path],
) -> tuple[list[dict[str, Any]], list[dict[str, Any]], list[dict[str, Any]], dict[str, Any]]:
    raw_corpus = json.loads(inputs["corpus"].read_text(encoding="utf-8"))
    if isinstance(raw_corpus, dict):
        nodes = list(raw_corpus.get("nodes", []))
        edges = list(raw_corpus.get("edges", []))
    elif isinstance(raw_corpus, list):
        nodes = list(raw_corpus)
        edges = []
    else:
        raise ValueError("corpus input must be a JSON list or {nodes, edges} object")

    if "edges" in inputs:
        raw_edges = json.loads(inputs["edges"].read_text(encoding="utf-8"))
        if not isinstance(raw_edges, list):
            raise ValueError("edges input must be a JSON array")
        edges = raw_edges

    raw_queries = json.loads(inputs["queries"].read_text(encoding="utf-8"))
    if not isinstance(raw_queries, list):
        raise ValueError("queries input must be a JSON array")
    queries: list[dict[str, Any]] = []
    for idx, q in enumerate(raw_queries):
        if isinstance(q, str):
            queries.append({"id": f"q{idx}", "text": q, "seed_ids": [], "hops": 1})
        elif isinstance(q, dict):
            queries.append(
                {
                    "id": str(q.get("id") or f"q{idx}"),
                    "text": str(q.get("text") or q.get("query") or ""),
                    "seed_ids": list(q.get("seed_ids") or []),
                    "hops": int(q.get("hops", 1)),
                    "as_of": q.get("as_of"),
                    "version": q.get("version"),
                    "scope": q.get("scope"),
                    "edge_predicates": list(q.get("edge_predicates") or []),
                    "target_predicates": list(q.get("target_predicates") or []),
                }
            )
        else:
            raise ValueError(f"unsupported query entry at index {idx}")

    gold: dict[str, Any] = {}
    if "gold" in inputs:
        raw_gold = json.loads(inputs["gold"].read_text(encoding="utf-8"))
        if isinstance(raw_gold, dict):
            gold = raw_gold

    return nodes, edges, queries, gold


def _send_driver(proc: subprocess.Popen[str], req: dict[str, Any]) -> dict[str, Any]:
    assert proc.stdin is not None and proc.stdout is not None
    proc.stdin.write(json.dumps(req, allow_nan=False) + "\n")
    proc.stdin.flush()
    line = proc.stdout.readline()
    if not line:
        stderr = proc.stderr.read() if proc.stderr else ""
        raise RuntimeError(f"comp-surrealdb-driver exited unexpectedly: {stderr}")
    reply = json.loads(line)
    if not reply.get("ok"):
        raise RuntimeError(f"comp-surrealdb-driver error: {reply.get('error')}")
    return reply


def _build_metrics(
    scoreboard: str,
    *,
    per_item: list[dict[str, Any]],
    timings_ms: list[float],
    ingest_s: float,
    num_items: int,
    storage_mib: float,
    driver_rss_mib: float,
    totals: dict[str, float | int],
    context: dict[str, Any] | None = None,
) -> dict[str, float]:
    ordered = sorted(timings_ms)
    n = max(1, len(per_item))
    if scoreboard == "latency_capacity":
        mean_ms = statistics.fmean(ordered) if ordered else 0.0
        stdev_ms = statistics.stdev(ordered) if len(ordered) > 1 else 0.0
        half_ci = 1.96 * stdev_ms / (len(ordered) ** 0.5) if len(ordered) > 1 else 0.0
        total_s = max(1e-9, sum(ordered) / 1000.0)
        metrics: dict[str, float] = {
            "p50_ms": _percentile(ordered, 0.50),
            "p95_ms": _percentile(ordered, 0.95),
            "p99_ms": _percentile(ordered, 0.99),
            "ci95_low_ms": max(0.0, mean_ms - half_ci),
            "ci95_high_ms": mean_ms + half_ci,
            "queries_per_s": len(ordered) / total_s,
            "ingest_items_per_s": num_items / max(1e-9, ingest_s),
            "ingest_to_ready_ms": ingest_s * 1000.0,
            "ready_to_search_ms": ingest_s * 1000.0,
            "peak_rss_mib": max(peak_rss_mib(), driver_rss_mib),
            "storage_mib": storage_mib,
        }
    elif scoreboard == "retrieval":
        pred_abstain = [bool(item.get("abstained", False)) for item in per_item]
        gold_abstain = [bool(item.get("gold_abstain", False)) for item in per_item]
        metrics = {
            "recall_at_5": sum(float(i.get("recall_at_5", 0.0)) for i in per_item) / n,
            "recall_at_10": sum(float(i.get("recall_at_10", 0.0)) for i in per_item) / n,
            "ndcg_at_10": sum(float(i.get("ndcg_at_10", 0.0)) for i in per_item) / n,
            "mrr": sum(float(i.get("mrr", 0.0)) for i in per_item) / n,
            "negative_abstention": abstention_recall(pred_abstain, gold_abstain),
            "complete_support_at_10": sum(
                float(i.get("complete_support_at_10", 0.0)) for i in per_item
            ) / n,
            "complete_evidence_recall": sum(
                float(i.get("complete_recall", 0.0)) for i in per_item
            ) / n,
            "exact_citation_accuracy": sum(float(i.get("exact_citation", 0.0)) for i in per_item) / n,
            "abstention_precision": abstention_precision(pred_abstain, gold_abstain),
            "abstention_recall": abstention_recall(pred_abstain, gold_abstain),
            "abstention_f1": abstention_f1(pred_abstain, gold_abstain),
            "historical_path_exact_match": sum(float(i.get("path_exact", 0.0)) for i in per_item) / n,
            "scope_isolation_violations": float(sum(int(i.get("scope_violations", 0)) for i in per_item)),
        }
    else:
        verified = max(1, sum(1 for i in per_item if i.get("correct")))
        metrics = {
            "accuracy": sum(1.0 for i in per_item if i.get("correct")) / n,
            "f1": sum(float(i.get("f1", 0.0)) for i in per_item) / n,
            "grounded_rate": sum(1.0 for i in per_item if i.get("grounded")) / n,
            "attribution_rate": sum(1.0 for i in per_item if i.get("attributed")) / n,
            "temporal_correctness": sum(1.0 for i in per_item if i.get("temporal_correct")) / n,
            "cost_usd": float(totals.get("cost_usd", 0.0)),
            "tokens_per_verified_answer": float(totals.get("total_tokens", 0)) / verified,
            "tool_calls_per_verified_answer": float(totals.get("tool_calls", 0)) / verified,
            "p50_ms": _percentile(ordered, 0.50),
            "p95_ms": _percentile(ordered, 0.95),
            "answer_ms": sum(float(i.get("answer_ms", 0.0)) for i in per_item) / n,
            "judge_ms": sum(float(i.get("judge_ms", 0.0)) for i in per_item) / n,
        }
    return filter_output_metrics(metrics, context)


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 3 graph + temporal benchmark on embedded SurrealDB."""
    driver_bin = resolve_driver_binary()
    if not driver_bin.is_file():
        raise FileNotFoundError(f"comp-surrealdb-driver binary not found at {driver_bin}")

    ctx = context if context is not None else json.loads(os.environ.get("FATHOMDB_ADAPTER_CONTEXT", "{}"))
    budget = ctx.get("budget") or {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
    checkpoint_root = ctx.get("checkpoint_root") or (artifact_root / "checkpoints")
    client = ReaderJudgeClient(budget)
    store = CheckpointStore(
        checkpoint_root,
        identity=build_checkpoint_identity(
            adapter="surrealdb_track3",
            definition=definition,
            inputs=inputs,
            model=client.model,
            dry_run=client.dry_run,
        ),
    )
    client.attach_checkpoint_store(store)

    settings = definition.get("settings", {})
    kv_backend = str(settings.get("kv_backend", "rocksdb"))
    temporal_mode = "transaction_time" if kv_backend == "surrealkv" else "world_time"

    nodes, edges, queries, gold = _load_graph_inputs(inputs)
    db_dir = artifact_root / "surrealdb-data"
    db_dir.mkdir(parents=True, exist_ok=True)
    endpoint = (
        f"surrealkv://{db_dir}?versioned=true"
        if kv_backend == "surrealkv"
        else f"rocksdb:{db_dir}"
    )

    proc = subprocess.Popen(
        [str(driver_bin)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    timings_ms: list[float] = []
    per_item: list[dict[str, Any]] = []
    driver_rss_mib = 0.0
    product_version = "3.3.0"
    try:
        open_reply = _send_driver(proc, {"op": "open", "endpoint": endpoint})
        product_version = str(open_reply.get("result") or "3.3.0")

        ingest_reply = _send_driver(
            proc,
            {"op": "batch_ingest", "nodes": nodes, "edges": edges},
        )
        ingest_s = float(ingest_reply["ns"]) / 1_000_000_000.0
        node_by_id = {str(n["id"]): n for n in nodes}

        for q in queries:
            qid = q["id"]
            if store.is_done(qid):
                cached = store.get(qid)
                if cached is not None:
                    payload = cached["payload"]
                    per_item.append(payload)
                    timings_ms.append(float(payload.get("latency_ms", 0.0)))
                continue

            hops = max(1, min(3, int(q.get("hops", 1))))
            seeds = list(q.get("seed_ids") or [])
            if not seeds and nodes:
                seeds = select_bm25_seeds(q["text"], nodes, scope=q.get("scope"), limit=3)

            trav_req = format_surreal_traverse_request(
                seeds,
                hops=hops,
                as_of=q.get("as_of"),
                version=q.get("version"),
                mode=temporal_mode if q.get("version") else "world_time",
                scope=q.get("scope"),
                edge_predicates=q.get("edge_predicates"),
                target_predicates=q.get("target_predicates"),
            )
            trav_reply = _send_driver(proc, trav_req)
            retrieval_ms = float(trav_reply["ns"]) / 1_000_000.0
            trav_result = trav_reply["result"]
            driver_rss_mib = max(driver_rss_mib, float(trav_result.get("peak_rss_mib", 0.0)))

            retrieved_ids: list[str] = []
            for rec in trav_result.get("nodes", []):
                lid = rec.get("logical_id") or str(rec.get("id", "")).removeprefix("node:")
                if lid:
                    retrieved_ids.append(str(lid))

            gold_entry = gold.get(qid, {})
            if isinstance(gold_entry, str):
                gold_entry = {"answer": gold_entry}
            expected_ids = list(gold_entry.get("evidence_ids") or [])
            gold_path = list(gold_entry.get("path") or expected_ids)
            raw_scope_violations = count_raw_scope_violations(
                retrieved_ids, node_by_id, q.get("scope")
            )

            scoreboard = definition["scoreboard"]
            if scoreboard == "answer":
                evidence = [
                    {"id": lid, "body": str(node_by_id.get(lid, {}).get("body", lid))}
                    for lid in retrieved_ids
                ]
                a_t0 = time.perf_counter_ns()
                ans = client.answer(q["text"], evidence, item_id=qid)
                answer_ms = (time.perf_counter_ns() - a_t0) / 1_000_000.0

                j_t0 = time.perf_counter_ns()
                judged = client.judge(
                    q["text"],
                    ans["answer"],
                    gold_entry,
                    item_id=qid,
                    evidence=evidence,
                    cited_ids=ans["cited_ids"],
                )
                judge_ms = (time.perf_counter_ns() - j_t0) / 1_000_000.0

                gold_text = str(gold_entry.get("answer", ""))
                f1 = (
                    1.0
                    if (
                        ans["abstained"]
                        and (
                            bool(gold_entry.get("abstain"))
                            or gold_text.strip() in {"", "INSUFFICIENT_EVIDENCE", "ABSTAIN"}
                        )
                    )
                    else token_f1(ans["answer"], gold_text)
                )
                cited_ids = list(ans["cited_ids"])
                abstained = bool(ans["abstained"])
                correct = bool(judged["correct"])
                grounded = bool(judged["grounded"])
                attributed = bool(judged["attributed"])
                temporal_correct = bool(judged["temporal_correct"])
                cost_usd = float(ans["cost_usd"]) + float(judged["cost_usd"])
                prompt_tokens = int(ans["prompt_tokens"]) + int(judged["prompt_tokens"])
                completion_tokens = int(ans["completion_tokens"]) + int(judged["completion_tokens"])
                total_ms = retrieval_ms + answer_ms + judge_ms
            else:
                answer_ms = 0.0
                judge_ms = 0.0
                f1 = 0.0
                abstained = len(retrieved_ids) == 0
                cited_ids = [] if abstained else retrieved_ids[: max(1, len(expected_ids))]
                correct = False
                grounded = False
                attributed = False
                temporal_correct = False
                cost_usd = 0.0
                prompt_tokens = 0
                completion_tokens = 0
                total_ms = retrieval_ms

            timings_ms.append(total_ms)
            payload = {
                "latency_ms": total_ms,
                "answer_ms": answer_ms,
                "judge_ms": judge_ms,
                "retrieved_ids": retrieved_ids,
                "abstained": abstained,
                "gold_abstain": bool(gold_entry.get("abstain", False)),
                "recall_at_5": recall_at_k(retrieved_ids, expected_ids, k=5),
                "recall_at_10": recall_at_k(retrieved_ids, expected_ids, k=10),
                "ndcg_at_10": ndcg_at_k(retrieved_ids, expected_ids, k=10),
                "mrr": reciprocal_rank(retrieved_ids, expected_ids, k=10),
                "complete_support_at_10": complete_support_at_k(retrieved_ids, expected_ids, k=10),
                "complete_recall": complete_evidence_recall(retrieved_ids, expected_ids),
                "exact_citation": exact_citation_accuracy(cited_ids, expected_ids)
                if expected_ids
                else 1.0,
                "path_exact": historical_path_exact_match(retrieved_ids, gold_path)
                if gold_path
                else 1.0,
                "scope_violations": raw_scope_violations,
                "correct": correct,
                "f1": f1,
                "grounded": grounded,
                "attributed": attributed,
                "temporal_correct": temporal_correct,
            }
            store.record(
                qid,
                payload,
                cost_usd=cost_usd,
                prompt_tokens=prompt_tokens,
                completion_tokens=completion_tokens,
                tool_calls=1,
            )
            per_item.append(payload)

        close_reply = _send_driver(proc, {"op": "close"})
        driver_rss_mib = max(
            driver_rss_mib, float(close_reply.get("result", {}).get("peak_rss_mib", 0.0))
        )
    finally:
        if proc.stdin:
            proc.stdin.close()
        proc.wait(timeout=10)

    storage_mib = sum(
        p.stat().st_size for p in db_dir.rglob("*") if p.is_file()
    ) / (1024.0 * 1024.0)
    metrics = _build_metrics(
        definition["scoreboard"],
        per_item=per_item,
        timings_ms=timings_ms,
        ingest_s=ingest_s,
        num_items=len(nodes) + len(edges),
        storage_mib=storage_mib,
        driver_rss_mib=driver_rss_mib,
        totals=store.totals(),
        context=ctx,
    )

    summary_path = artifact_root / "summary.json"
    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track3-detail.v1",
                "product": "SurrealDB",
                "surrealdb_version": product_version,
                "temporal_mode": temporal_mode,
                "queries_completed": len(per_item),
                "ingest_s": ingest_s,
                "latency_ms": _percentile(sorted(timings_ms), 0.50),
                "storage_mib": storage_mib,
                "cost_usd": float(store.totals().get("cost_usd", 0.0)),
                "totals": store.totals(),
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
            "product_version": (
                definition["product"]["version"]
                if isinstance(definition.get("product"), dict)
                and definition["product"].get("version")
                else product_version
            ),
            **definition["target_hardware"],
            "settings": settings,
            "workload": definition["workload"],
            "measurement": definition["measurement"],
            "queries_completed": len(per_item),
            "errors": 0,
        },
        "metrics": metrics,
        "source": {"url": None, "locator": str(summary_path), "sha256": _sha(summary_path)},
        "comparability": "candidate_match",
        "reason": None,
    }
