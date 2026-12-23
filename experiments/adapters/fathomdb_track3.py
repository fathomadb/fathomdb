"""Track 3 graph + temporal competitive adapter for FathomDB."""

from __future__ import annotations

import hashlib
import itertools
import json
import os
import shutil
import statistics
import time
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import fathomdb
from fathomdb import (
    CurrentGraphReadContextV1,
    Engine,
    GraphExpandRequestV1,
    GraphExplicitSeedV1,
    GraphQuerySeedV1,
    IdSpace,
    ProjectionRole,
    ProjectionSpec,
    PropertyPredicate,
    ReadContextV1,
    ReadView,
    SearchFilter,
)

from experiments import _lib
from experiments.adapters import _common
from experiments.adapters._common import (
    BudgetExceededError,
    CheckpointStore,
    ReaderJudgeClient,
    UnboundedSpendingError,
    abstention_f1,
    abstention_precision,
    abstention_recall,
    build_checkpoint_identity,
    complete_evidence_recall,
    complete_support_at_k,
    exact_citation_accuracy,
    filter_output_metrics,
    historical_path_exact_match,
    ndcg_at_k,
    peak_rss_mib,
    recall_at_k,
    reciprocal_rank,
    token_f1,
)
from experiments.fathomdb_test_setup import prepare_test_database


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _percentile(sorted_values: list[float], fraction: float) -> float:
    if not sorted_values:
        return 0.0
    idx = max(0, min(len(sorted_values) - 1, int(len(sorted_values) * fraction + 0.999999) - 1))
    return float(sorted_values[idx])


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
            queries.append({"id": f"q{idx}", "text": q, "hops": 1})
        elif isinstance(q, dict):
            queries.append(
                {
                    "id": str(q.get("id") or f"q{idx}"),
                    "text": str(q.get("text") or q.get("query") or ""),
                    "seed_ids": list(q.get("seed_ids") or []),
                    "hops": int(q.get("hops", 1)),
                    "as_of": q.get("as_of"),
                    "scope": q.get("scope"),
                    "edge_kinds": list(q.get("edge_kinds") or []),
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


def order_graph_candidates(
    seeds: Sequence[Any],
    targets: Sequence[Any],
    *,
    mode: str = "concat",
) -> list[str]:
    """Order already-collected graph seeds and targets deterministically without gold access.

    Supported modes:
    - ``"concat"`` (default, immutable control): ``(*seeds, *targets)`` with first-occurrence
      deduplication.
    - ``"interleave"`` (opt-in adapter control): round-robin interleaving of deduplicated
      seeds and targets with first-occurrence deduplication. Preserves the exact candidate
      set and cardinality of ``"concat"`` without mutating ``seeds`` or ``targets``.
    """
    if mode not in {"concat", "interleave"}:
        raise ValueError(f"unsupported candidate_ordering mode: {mode!r}")

    if mode == "concat":
        seen_ids: set[str] = set()
        ordered: list[str] = []
        for item_obj in (*seeds, *targets):
            lid = str(item_obj.logical_id)
            if lid not in seen_ids:
                seen_ids.add(lid)
                ordered.append(lid)
        return ordered

    seed_ids: list[str] = []
    seen_seeds: set[str] = set()
    for item_obj in seeds:
        lid = str(item_obj.logical_id)
        if lid not in seen_seeds:
            seen_seeds.add(lid)
            seed_ids.append(lid)

    target_ids: list[str] = []
    seen_targets: set[str] = set()
    for item_obj in targets:
        lid = str(item_obj.logical_id)
        if lid not in seen_seeds and lid not in seen_targets:
            seen_targets.add(lid)
            target_ids.append(lid)

    ordered = []
    seen_out: set[str] = set()
    for s_id, t_id in itertools.zip_longest(seed_ids, target_ids):
        if s_id is not None and s_id not in seen_out:
            seen_out.add(s_id)
            ordered.append(s_id)
        if t_id is not None and t_id not in seen_out:
            seen_out.add(t_id)
            ordered.append(t_id)
    return ordered


def _format_temporal_query(query_text: str, hops: int, as_of: int | str | None) -> str:
    """Format canonical Track 3 hop/as_of query descriptor for diagnostics."""
    hop_clamped = max(1, min(3, int(hops)))
    if as_of is None:
        return f"[hops={hop_clamped}] {query_text}"
    return f"[hops={hop_clamped} as_of={as_of}] {query_text}"


def _build_metrics(
    scoreboard: str,
    *,
    per_item: list[dict[str, Any]],
    timings_ms: list[float],
    ingest_s: float,
    num_items: int,
    storage_mib: float,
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
            "peak_rss_mib": peak_rss_mib(),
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
    """Run Track 3 graph + temporal benchmark on FathomDB."""
    settings = definition.get("settings", {})
    if "fathomdb_bin" in settings:
        raise ValueError("fathomdb_bin must not be placed in safe settings")

    ctx = context if context is not None else json.loads(os.environ.get("FATHOMDB_ADAPTER_CONTEXT", "{}"))
    budget = ctx.get("budget") or {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
    checkpoint_root = ctx.get("checkpoint_root") or (artifact_root / "checkpoints")
    client = ReaderJudgeClient(budget)
    store = CheckpointStore(
        checkpoint_root,
        identity=build_checkpoint_identity(
            adapter="fathomdb_track3",
            definition=definition,
            inputs=inputs,
            model=client.model,
            dry_run=client.dry_run,
        ),
    )
    client.attach_checkpoint_store(store)

    nodes, edges, queries, gold = _load_graph_inputs(inputs)
    fathomdb_bin = str(
        ctx.get("fathomdb_bin")
        or os.environ.get("FATHOMDB_BIN")
        or shutil.which("fathomdb")
        or "fathomdb"
    )
    embedder = str(settings.get("embedder", "none"))
    embed_device = str(settings.get("embed_device", "cpu"))
    rerank_device = str(settings.get("rerank_device", "cpu"))
    drain_timeout_s = max(120.0, float(settings.get("drain_timeout_s", 120.0)))
    prepared = prepare_test_database(
        artifact_root,
        test_id="fathomdb-track3",
        embed_device=embed_device,
        rerank_device=rerank_device,
        embedder=embedder,
        warm_cache=(embedder == "default"),
        check_reranker=False,
        fathomdb_bin=fathomdb_bin,
    )

    engine = Engine.open(str(prepared.database_path), use_default_embedder=(embedder == "default"))
    timings_ms: list[float] = []
    per_item: list[dict[str, Any]] = []
    ingest_s = 0.0
    try:
        projections = [
            ProjectionSpec(
                name="scope",
                roles=frozenset({ProjectionRole.FILTERABLE}),
            )
        ]
        if embedder == "default":
            projections.append(
                ProjectionSpec(
                    name="dense",
                    roles=frozenset({ProjectionRole.SEARCHABLE}),
                    vector=True,
                )
            )
        if hasattr(engine, "configure_projections"):
            engine.configure_projections(projections)
        rows: list[dict[str, Any]] = []
        for node in nodes:
            item: dict[str, Any] = {
                "kind": str(node.get("kind", "entity")),
                "body": str(node.get("body", node.get("id", ""))),
                "logical_id": str(node["id"]),
                "source_id": str(node.get("source_id") or f"track3:{node['id']}"),
            }
            if node.get("valid_from") is not None:
                item["valid_from"] = int(node["valid_from"])
            if node.get("valid_until") is not None:
                item["valid_until"] = int(node["valid_until"])
            props = dict(node.get("properties") or {})
            if node.get("scope") is not None and "scope" not in props:
                props["scope"] = str(node["scope"])
            if props:
                item["properties"] = props
            rows.append(item)

        for edge in edges:
            edge_obj: dict[str, Any] = {
                "kind": str(edge.get("kind", "relates")),
                "from": str(edge["from"]),
                "to": str(edge["to"]),
                "source_id": str(edge.get("source_id") or f"track3:edge:{edge['from']}->{edge['to']}"),
            }
            t_valid = edge.get("t_valid", edge.get("valid_from"))
            if t_valid is not None:
                edge_obj["t_valid"] = int(t_valid)
            t_invalid = edge.get("t_invalid", edge.get("valid_until"))
            if t_invalid is not None:
                edge_obj["t_invalid"] = int(t_invalid)
            edge_props = dict(edge.get("properties") or {})
            if edge_props:
                edge_obj["properties"] = edge_props
            rows.append({"edge": edge_obj})

        ingest_started = time.perf_counter()
        if rows:
            engine.write(rows)
            engine.drain(timeout_s=drain_timeout_s)
        ingest_s = time.perf_counter() - ingest_started

        node_by_id = {str(n["id"]): n for n in nodes}
        top_k = int(definition["workload"].get("top_k", 10))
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
            as_of = q.get("as_of")
            as_of_int = int(as_of) if isinstance(as_of, int) and not isinstance(as_of, bool) else None
            _ = _format_temporal_query(q["text"], hops, as_of)

            t0 = time.perf_counter_ns()
            seed_ids = list(q.get("seed_ids") or [])
            seed_spec: Any = (
                GraphExplicitSeedV1(
                    schema_version=1,
                    type="explicit",
                    logical_ids=tuple(
                        IdSpace(space="logical", value=str(s))
                        for s in seed_ids
                    ),
                )
                if seed_ids
                else GraphQuerySeedV1(
                    schema_version=1,
                    type="query",
                    text=q["text"],
                    ranked_limit=top_k,
                )
            )
            edge_preds = tuple(
                PropertyPredicate(key=str(p["key"]), op=p["op"], value=p["value"])
                for p in (q.get("edge_predicates") or [])
            )
            target_preds_list = [
                PropertyPredicate(key=str(p["key"]), op=p["op"], value=p["value"])
                for p in (q.get("target_predicates") or [])
            ]
            q_scope = q.get("scope")
            if q_scope is not None:
                target_preds_list.append(
                    PropertyPredicate(key="scope", op="eq", value=str(q_scope))
                )
            read_ctx = ReadContextV1(
                view=ReadView(valid_as_of=as_of_int),
                eligibility=(
                    SearchFilter(
                        property_predicates=(
                            PropertyPredicate(key="scope", op="eq", value=str(q_scope)),
                        )
                    )
                    if q_scope is not None
                    else SearchFilter()
                ),
            )
            req = GraphExpandRequestV1(
                schema_version=1,
                seed=seed_spec,
                direction="outgoing",
                edge_kinds=tuple(str(k) for k in (q.get("edge_kinds") or ())),
                target_kinds=(),
                context=CurrentGraphReadContextV1(
                    schema_version=1,
                    type="current",
                    context=read_ctx,
                ),
                max_depth=hops,
                result_limit=top_k,
                max_work_units=str(settings.get("max_work_units", "10000")),
                include_explanation=False,
                edge_predicates=edge_preds,
                target_predicates=tuple(target_preds_list),
            )
            candidate_ordering = str(settings.get("candidate_ordering", "concat"))
            if hasattr(engine, "_native"):
                expanded = fathomdb.graph.expand(engine, req)
                raw_candidate_ids = [
                    str(item_obj.logical_id)
                    for item_obj in (*expanded.seeds, *expanded.targets)
                ]
                retrieved_ids = order_graph_candidates(
                    expanded.seeds,
                    expanded.targets,
                    mode=candidate_ordering,
                )
            else:
                frozen = engine.freeze_read_context(read_ctx)
                expanded = engine.search_expand_frozen(
                    q["text"], frozen, depth=hops, limit=top_k
                )
                raw_candidate_ids = list(expanded.all_logical_ids)
                retrieved_ids = list(raw_candidate_ids)
            scope_obs = _common.summarize_scope_observation(
                mode="native_scope_constrained",
                raw_candidate_ids=raw_candidate_ids,
                final_candidate_ids=retrieved_ids,
                node_by_id=node_by_id,
                allowed_scope=q_scope,
            )
            raw_scope_violations = scope_obs["raw_scope_violations"]
            retrieval_ms = (time.perf_counter_ns() - t0) / 1_000_000.0

            gold_entry = gold.get(qid, {})
            if isinstance(gold_entry, str):
                gold_entry = {"answer": gold_entry}
            expected_ids = list(gold_entry.get("evidence_ids") or [])
            gold_path = list(gold_entry.get("path") or expected_ids)

            scoreboard = definition["scoreboard"]
            if scoreboard == "answer":
                evidence = [
                    {"id": lid, "body": str(node_by_id.get(lid, {}).get("body", lid))}
                    for lid in retrieved_ids
                ]
                try:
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
                except (BudgetExceededError, UnboundedSpendingError) as exc:
                    store.reload_spend_ledger()
                    totals = store.totals()
                    blocked_reason = _common.blocked_reason_for_spend_error(exc)
                    summary_path = artifact_root / "summary.json"
                    summary_path.parent.mkdir(parents=True, exist_ok=True)
                    summary_path.write_text(
                        json.dumps(
                            {
                                "schema_version": "competitive.track3-detail.v1",
                                "product": "FathomDB",
                                "fathomdb_version": getattr(fathomdb, "__version__", "0.0.0"),
                                "blocked": True,
                                "reason": blocked_reason,
                                "detail": str(exc),
                                "ingest_s": ingest_s,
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
                            "sha256": _sha(summary_path),
                        },
                        "comparability": "context_only",
                        "reason": blocked_reason,
                    }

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
                judge_meta: dict[str, Any] = {
                    "judge_methodology": judged.get("judge_methodology"),
                    "evidence_supplied": judged.get("evidence_supplied"),
                    "cited_ids_supplied": judged.get("cited_ids_supplied"),
                    "dry_run_heuristic": judged.get("dry_run_heuristic"),
                    "evidence_item_count": judged.get("evidence_item_count"),
                }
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
                judge_meta = {}
                cost_usd = 0.0
                prompt_tokens = 0
                completion_tokens = 0
                total_ms = retrieval_ms

            timings_ms.append(total_ms)
            payload = {
                "query_id": qid,
                "scope": str(q_scope) if q_scope is not None else None,
                "expected_ids": [str(x) for x in expected_ids],
                "gold_path": [str(x) for x in gold_path],
                "latency_ms": total_ms,
                "answer_ms": answer_ms,
                "judge_ms": judge_ms,
                "raw_candidate_ids": raw_candidate_ids,
                "retrieved_ids": retrieved_ids,
                "cited_ids": cited_ids,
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
                "scope_violations": int(raw_scope_violations) if raw_scope_violations is not None else None,
                "scope_observation": scope_obs,
                "correct": correct,
                "f1": f1,
                "grounded": grounded,
                "attributed": attributed,
                "temporal_correct": temporal_correct,
                **judge_meta,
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
    finally:
        engine.close()

    storage_mib = sum(
        p.stat().st_size for p in prepared.database_path.parent.glob("fathomdb.sqlite*")
    ) / (1024.0 * 1024.0)
    scope_obs_summary = _common.aggregate_scope_observations(
        [
            item.get("scope_observation")
            or _common.summarize_scope_observation(
                mode="unavailable",
                raw_candidate_ids=None,
                final_candidate_ids=item.get("retrieved_ids") or [],
                node_by_id=node_by_id,
                allowed_scope=None,
            )
            for item in per_item
        ],
        default_mode="native_scope_constrained",
    )
    summary_path = artifact_root / "summary.json"
    if not scope_obs_summary["scope_observation_complete"]:
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track3-detail.v1",
                    "product": "FathomDB",
                    "fathomdb_version": getattr(fathomdb, "__version__", "0.0.0"),
                    "blocked": True,
                    "reason": "scope_observation_unavailable",
                    "queries_completed": len(per_item),
                    "ingest_s": ingest_s,
                    "storage_mib": storage_mib,
                    "scope_observation": scope_obs_summary,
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
            "status": "blocked",
            "observed": None,
            "metrics": {},
            "source": {"url": None, "locator": str(summary_path), "sha256": _sha(summary_path)},
            "comparability": "context_only",
            "reason": "scope_observation_unavailable",
        }

    metrics = _build_metrics(
        definition["scoreboard"],
        per_item=per_item,
        timings_ms=timings_ms,
        ingest_s=ingest_s,
        num_items=len(nodes) + len(edges),
        storage_mib=storage_mib,
        totals=store.totals(),
        context=ctx,
    )

    ranking_rows = [
        _common.build_track3_ranking_row(
            query_id=str(item.get("query_id") or f"q{idx}"),
            scope=item.get("scope"),
            gold_abstain=bool(item.get("gold_abstain", False)),
            expected_ids=item.get("expected_ids") or [],
            gold_path=item.get("gold_path") or [],
            raw_candidate_ids=item.get("raw_candidate_ids") or [],
            retrieved_ids=item.get("retrieved_ids") or [],
            cited_ids=item.get("cited_ids") or [],
            scope_observation=item["scope_observation"],
            latency_ms=float(item.get("latency_ms", 0.0)),
            cutoff_k=10,
        )
        for idx, item in enumerate(per_item)
    ]
    per_query_rankings = _common.write_track3_rankings_jsonl(
        artifact_root / "rankings.jsonl", ranking_rows
    )
    macro_metrics = _common.compute_track3_macro_metrics(ranking_rows)
    resolved_version = str(
        definition["product"]["version"]
        if isinstance(definition.get("product"), dict)
        and definition["product"].get("version")
        else getattr(fathomdb, "__version__", "0.0.0")
    )

    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track3-detail.v1",
                "product": "FathomDB",
                "product_version": resolved_version,
                "fathomdb_version": getattr(fathomdb, "__version__", "0.0.0"),
                "config_sha256": _lib.config_sha256(definition),
                "inputs_sha256": _common.hash_input_files(inputs),
                "doctor_path": str(prepared.doctor_path),
                "doctor_sha256": _sha(prepared.doctor_path),
                "queries_completed": len(per_item),
                "cutoff_k": 10,
                "max_returned_candidates": max(
                    (len(item.get("retrieved_ids") or []) for item in per_item), default=0
                ),
                "per_query_rankings": per_query_rankings,
                "macro_metrics": macro_metrics,
                "adapter_capabilities": {
                    "candidate_generation": "native_graph_expand",
                    "seed_selection": "explicit_or_native_query_seed",
                    "seed_scope_prefilter": True,
                    "traversal_cap": int(definition["workload"].get("top_k", 10)),
                    "ranking_cutoff": 10,
                    "scope_observation_mode": "native_scope_constrained",
                    "missing_scope_behavior": "excluded_when_scope_predicate_set",
                },
                "ingest_s": ingest_s,
                "latency_ms": _percentile(sorted(timings_ms), 0.50),
                "storage_mib": storage_mib,
                "scope_observation": scope_obs_summary,
                **(
                    _common.summarize_judge_methodology(per_item, dry_run=client.dry_run)
                    if definition["scoreboard"] == "answer"
                    else {}
                ),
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
            "product_version": str(
                definition["product"]["version"]
                if isinstance(definition.get("product"), dict)
                and definition["product"].get("version")
                else getattr(fathomdb, "__version__", "0.0.0")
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
