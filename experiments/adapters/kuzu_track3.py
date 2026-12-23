"""Track 3 embedded property-graph competitive adapter for Kuzu (>=0.11.3,<1)."""

from __future__ import annotations

import hashlib
import json
import math
import os
import re
import statistics
import time
from collections import Counter, deque
from pathlib import Path
from typing import Any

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


_STOPWORDS = frozenset(
    {
        "a", "an", "and", "are", "as", "at", "be", "been", "being", "but", "by",
        "did", "do", "does", "for", "from", "had", "has", "have", "how", "if",
        "in", "is", "it", "its", "of", "on", "or", "so", "than", "that", "the",
        "then", "these", "this", "those", "to", "was", "were", "what", "when",
        "where", "which", "who", "why", "with",
    }
)
_WORD_RE = re.compile(r"[a-z0-9]+")


def _filtered_tokens(text: str) -> list[str]:
    return [t for t in _WORD_RE.findall(text.lower()) if t not in _STOPWORDS]


def select_bm25_seeds(
    query_text: str,
    nodes: list[dict[str, Any]],
    *,
    scope: str | None = None,
    limit: int = 3,
) -> list[str]:
    """Select top BM25-ranked seed node IDs after stopword filtering and scope gating."""
    q_tokens = _filtered_tokens(query_text)
    if not q_tokens or not nodes:
        return []
    scoped_nodes = [
        n
        for n in nodes
        if scope is None
        or (n.get("scope") or (n.get("properties") or {}).get("scope") or "default") == scope
    ]
    if not scoped_nodes:
        return []
    doc_tokens = [_filtered_tokens(str(n.get("body", ""))) for n in scoped_nodes]
    avgdl = max(1.0, sum(len(dt) for dt in doc_tokens) / len(doc_tokens))
    df: Counter[str] = Counter()
    for dt in doc_tokens:
        for tok in set(dt):
            df[tok] += 1
    n_docs = len(scoped_nodes)
    k1, b = 1.5, 0.75
    scored: list[tuple[float, str]] = []
    for node, dt in zip(scoped_nodes, doc_tokens, strict=True):
        if not dt:
            continue
        tf = Counter(dt)
        dl = len(dt)
        score = 0.0
        for qt in q_tokens:
            if qt not in tf:
                continue
            idf = math.log((n_docs - df[qt] + 0.5) / (df[qt] + 0.5) + 1.0)
            freq = tf[qt]
            score += idf * (freq * (k1 + 1.0)) / (freq + k1 * (1.0 - b + b * dl / avgdl))
        if score > 0.0:
            scored.append((score, str(node["id"])))
    scored.sort(key=lambda item: item[0], reverse=True)
    return [nid for _, nid in scored[: max(1, limit)]]


def _matches_predicates(record: dict[str, Any], predicates: list[dict[str, Any]]) -> bool:
    props = record.get("properties") if isinstance(record.get("properties"), dict) else {}
    for pred in predicates:
        key = str(pred["key"])
        op = str(pred["op"])
        expected = pred["value"]
        if key in record:
            actual = record[key]
        elif key in props:
            actual = props[key]
        else:
            return False
        if isinstance(actual, (int, float)) and not isinstance(actual, bool) and isinstance(expected, (int, float)) and not isinstance(expected, bool):
            ok = {
                "eq": actual == expected,
                "ne": actual != expected,
                "lt": actual < expected,
                "lte": actual <= expected,
                "gt": actual > expected,
                "gte": actual >= expected,
            }.get(op, False)
        else:
            ok = {
                "eq": actual == expected,
                "ne": actual != expected,
                "lt": str(actual) < str(expected),
                "lte": str(actual) <= str(expected),
                "gt": str(actual) > str(expected),
                "gte": str(actual) >= str(expected),
            }.get(op, False)
        if not ok:
            return False
    return True


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _percentile(sorted_values: list[float], fraction: float) -> float:
    if not sorted_values:
        return 0.0
    idx = max(0, min(len(sorted_values) - 1, int(len(sorted_values) * fraction + 0.999999) - 1))
    return float(sorted_values[idx])


def format_kuzu_traverse_cypher(hops: int, *, has_as_of: bool) -> str:
    """Build parameterized 1-3 hop Kuzu Cypher query with optional world-time filter."""
    hop_clamped = max(1, min(3, int(hops)))
    if has_as_of:
        return (
            f"MATCH (s:Entity {{id: $seed_id}})-[r:Relates*1..{hop_clamped}]->(t:Entity) "
            "WHERE (t.valid_from IS NULL OR t.valid_from <= $as_of) "
            "AND (t.valid_until IS NULL OR t.valid_until > $as_of) "
            "RETURN DISTINCT t.id, t.body, t.scope"
        )
    return (
        f"MATCH (s:Entity {{id: $seed_id}})-[r:Relates*1..{hop_clamped}]->(t:Entity) "
        "RETURN DISTINCT t.id, t.body, t.scope"
    )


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
    """Run Track 3 graph + temporal benchmark on embedded Kuzu."""
    import kuzu  # type: ignore[import-not-found]

    ctx = context if context is not None else json.loads(os.environ.get("FATHOMDB_ADAPTER_CONTEXT", "{}"))
    budget = ctx.get("budget") or {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
    checkpoint_root = ctx.get("checkpoint_root") or (artifact_root / "checkpoints")
    client = ReaderJudgeClient(budget)
    store = CheckpointStore(
        checkpoint_root,
        identity=build_checkpoint_identity(
            adapter="kuzu_track3",
            definition=definition,
            inputs=inputs,
            model=client.model,
            dry_run=client.dry_run,
        ),
    )
    client.attach_checkpoint_store(store)

    nodes, edges, queries, gold = _load_graph_inputs(inputs)
    db_dir = artifact_root / "kuzu-db"
    db = kuzu.Database(str(db_dir))
    conn = kuzu.Connection(db)

    conn.execute(
        "CREATE NODE TABLE IF NOT EXISTS Entity("
        "id STRING, body STRING, scope STRING, valid_from INT64, valid_until INT64, props STRING, PRIMARY KEY (id))"
    )
    conn.execute(
        "CREATE REL TABLE IF NOT EXISTS Relates("
        "FROM Entity TO Entity, kind STRING, valid_from INT64, valid_until INT64, props STRING)"
    )

    ingest_started = time.perf_counter()
    for node in nodes:
        conn.execute(
            "MERGE (e:Entity {id: $id}) SET e.body = $body, e.scope = $scope, "
            "e.valid_from = $vf, e.valid_until = $vu, e.props = $props",
            {
                "id": str(node["id"]),
                "body": str(node.get("body", node["id"])),
                "scope": str(node.get("scope", "default")),
                "vf": int(node["valid_from"]) if node.get("valid_from") is not None else None,
                "vu": int(node["valid_until"]) if node.get("valid_until") is not None else None,
                "props": json.dumps(node.get("properties") or {}, sort_keys=True),
            },
        )
    for edge in edges:
        conn.execute(
            "MATCH (a:Entity {id: $from}), (b:Entity {id: $to}) "
            "CREATE (a)-[:Relates {kind: $kind, valid_from: $vf, valid_until: $vu, props: $props}]->(b)",
            {
                "from": str(edge["from"]),
                "to": str(edge["to"]),
                "kind": str(edge.get("kind", "relates")),
                "vf": int(edge["valid_from"]) if edge.get("valid_from") is not None else None,
                "vu": int(edge["valid_until"]) if edge.get("valid_until") is not None else None,
                "props": json.dumps(edge.get("properties") or {}, sort_keys=True),
            },
        )
    ingest_s = time.perf_counter() - ingest_started

    timings_ms: list[float] = []
    per_item: list[dict[str, Any]] = []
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
        as_of = q.get("as_of")
        as_of_int = int(as_of) if isinstance(as_of, int) and not isinstance(as_of, bool) else None
        q_scope = q.get("scope")
        edge_preds = list(q.get("edge_predicates") or [])
        target_preds = list(q.get("target_predicates") or [])
        seeds = list(q.get("seed_ids") or [])
        if not seeds and nodes:
            seeds = select_bm25_seeds(q["text"], nodes, scope=q_scope, limit=3)

        t0 = time.perf_counter_ns()
        visited: list[str] = []
        raw_candidate_ids: list[str] = []
        dropped_foreign_count = 0
        missing_scope_defaulted_count = 0
        seen: set[str] = set()
        queue: deque[tuple[str, int]] = deque()
        for sid in seeds:
            raw_candidate_ids.append(str(sid))
            if sid in node_by_id:
                node_meta = node_by_id[sid]
                raw_seed_scope = node_meta.get("scope")
                if raw_seed_scope is None or (
                    isinstance(raw_seed_scope, str) and not raw_seed_scope.strip()
                ):
                    seed_scope = "default"
                    if q_scope is not None:
                        missing_scope_defaulted_count += 1
                else:
                    seed_scope = str(raw_seed_scope)
                if q_scope is not None and seed_scope != str(q_scope):
                    dropped_foreign_count += 1
                    continue
                if as_of_int is not None:
                    vf = node_meta.get("valid_from")
                    vu = node_meta.get("valid_until")
                    if vf is not None and int(vf) > as_of_int:
                        continue
                    if vu is not None and int(vu) <= as_of_int:
                        continue
            if sid not in seen:
                seen.add(sid)
                visited.append(sid)
                queue.append((sid, 0))

        while queue:
            curr, depth = queue.popleft()
            if depth >= hops:
                continue
            if as_of_int is not None:
                res = conn.execute(
                    "MATCH (a:Entity {id: $cid})-[r:Relates]->(b:Entity) "
                    "WHERE (r.valid_from IS NULL OR r.valid_from <= $as_of) "
                    "AND (r.valid_until IS NULL OR r.valid_until > $as_of) "
                    "AND (b.valid_from IS NULL OR b.valid_from <= $as_of) "
                    "AND (b.valid_until IS NULL OR b.valid_until > $as_of) "
                    "RETURN b.id, b.scope, b.props, r.kind, r.props",
                    {"cid": curr, "as_of": as_of_int},
                )
            else:
                res = conn.execute(
                    "MATCH (a:Entity {id: $cid})-[r:Relates]->(b:Entity) "
                    "RETURN b.id, b.scope, b.props, r.kind, r.props",
                    {"cid": curr},
                )
            while res.has_next():
                row = res.get_next()
                nid = str(row[0])
                raw_b_scope = row[1]
                if raw_b_scope is None or (
                    isinstance(raw_b_scope, str) and not raw_b_scope.strip()
                ):
                    b_scope = "default"
                    if q_scope is not None:
                        missing_scope_defaulted_count += 1
                else:
                    b_scope = str(raw_b_scope)
                b_props = json.loads(row[2]) if row[2] else {}
                r_kind = str(row[3] or "relates")
                r_props = json.loads(row[4]) if row[4] else {}
                raw_candidate_ids.append(nid)
                if q_scope is not None and b_scope != str(q_scope):
                    dropped_foreign_count += 1
                    continue
                if edge_preds and not _matches_predicates({"kind": r_kind, "properties": r_props}, edge_preds):
                    continue
                if nid not in seen:
                    seen.add(nid)
                    queue.append((nid, depth + 1))
                    if not target_preds or _matches_predicates({"id": nid, "scope": b_scope, "properties": b_props}, target_preds):
                        visited.append(nid)

        retrieval_ms = (time.perf_counter_ns() - t0) / 1_000_000.0
        gold_entry = gold.get(qid, {})
        if isinstance(gold_entry, str):
            gold_entry = {"answer": gold_entry}
        expected_ids = list(gold_entry.get("evidence_ids") or [])
        gold_path = list(gold_entry.get("path") or expected_ids)
        scope_obs = _common.summarize_scope_observation(
            mode="adapter_post_filtered",
            raw_candidate_ids=raw_candidate_ids,
            final_candidate_ids=visited,
            node_by_id=node_by_id,
            allowed_scope=q_scope,
            post_filter_dropped_foreign_count=dropped_foreign_count,
            missing_scope_defaulted_count=missing_scope_defaulted_count,
        )
        raw_scope_violations = scope_obs["raw_scope_violations"]

        scoreboard = definition["scoreboard"]
        if scoreboard == "answer":
            evidence = [
                {"id": lid, "body": str(node_by_id.get(lid, {}).get("body", lid))}
                for lid in visited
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
                for handle in (conn, db):
                    close_fn = getattr(handle, "close", None)
                    if callable(close_fn):
                        close_fn()
                store.reload_spend_ledger()
                totals = store.totals()
                blocked_reason = _common.blocked_reason_for_spend_error(exc)
                summary_path = artifact_root / "summary.json"
                summary_path.parent.mkdir(parents=True, exist_ok=True)
                summary_path.write_text(
                    json.dumps(
                        {
                            "schema_version": "competitive.track3-detail.v1",
                            "product": "Kuzu",
                            "kuzu_version": getattr(kuzu, "__version__", "0.11.3"),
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
            abstained = len(visited) == 0
            cited_ids = [] if abstained else visited[: max(1, len(expected_ids))]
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
            "retrieved_ids": visited,
            "cited_ids": cited_ids,
            "abstained": abstained,
            "gold_abstain": bool(gold_entry.get("abstain", False)),
            "recall_at_5": recall_at_k(visited, expected_ids, k=5),
            "recall_at_10": recall_at_k(visited, expected_ids, k=10),
            "ndcg_at_10": ndcg_at_k(visited, expected_ids, k=10),
            "mrr": reciprocal_rank(visited, expected_ids, k=10),
            "complete_support_at_10": complete_support_at_k(visited, expected_ids, k=10),
            "complete_recall": complete_evidence_recall(visited, expected_ids),
            "exact_citation": exact_citation_accuracy(cited_ids, expected_ids),
            "path_exact": historical_path_exact_match(visited, gold_path)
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

    for handle in (conn, db):
        close_fn = getattr(handle, "close", None)
        if callable(close_fn):
            close_fn()
    wal_path = Path(f"{db_dir}.wal")
    storage_bytes = (
        db_dir.stat().st_size
        if db_dir.is_file()
        else sum(p.stat().st_size for p in db_dir.rglob("*") if p.is_file())
    )
    if wal_path.is_file():
        storage_bytes += wal_path.stat().st_size
    storage_mib = storage_bytes / (1024.0 * 1024.0)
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
        default_mode="adapter_post_filtered",
    )
    summary_path = artifact_root / "summary.json"
    if not scope_obs_summary["scope_observation_complete"]:
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track3-detail.v1",
                    "product": "Kuzu",
                    "kuzu_version": getattr(kuzu, "__version__", "0.11.3"),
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
        else getattr(kuzu, "__version__", "0.11.3")
    )

    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track3-detail.v1",
                "product": "Kuzu",
                "product_version": resolved_version,
                "kuzu_version": getattr(kuzu, "__version__", "0.11.3"),
                "config_sha256": _lib.config_sha256(definition),
                "inputs_sha256": _common.hash_input_files(inputs),
                "queries_completed": len(per_item),
                "cutoff_k": 10,
                "max_returned_candidates": max(
                    (len(item.get("retrieved_ids") or []) for item in per_item), default=0
                ),
                "per_query_rankings": per_query_rankings,
                "macro_metrics": macro_metrics,
                "adapter_capabilities": {
                    "candidate_generation": "cypher_bfs_adapter_filtered",
                    "seed_selection": "explicit_or_select_bm25_seeds",
                    "seed_scope_prefilter": True,
                    "traversal_cap": None,
                    "ranking_cutoff": 10,
                    "scope_observation_mode": "adapter_post_filtered",
                    "missing_scope_behavior": "defaulted_to_default_on_ingest",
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
            "product_version": (
                definition["product"]["version"]
                if isinstance(definition.get("product"), dict)
                and definition["product"].get("version")
                else getattr(kuzu, "__version__", "0.11.3")
            ),
            **definition["target_hardware"],
            "settings": definition["settings"],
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
