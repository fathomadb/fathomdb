"""Track 1 stdlib SQLite + FTS5 competitive adapter and shared Track 1 helpers."""

from __future__ import annotations

import hashlib
import json
import math
import os
import platform
import random
import re
import sqlite3
import time
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Any

from experiments import _lib
from experiments.adapters import _common

_TOKEN_RE = re.compile(r"[A-Za-z0-9]+")


def digest_file(path: Path) -> str:
    """Return lowercase SHA-256 hex digest of ``path``."""
    return hashlib.sha256(path.read_bytes()).hexdigest()


def percentile(sorted_values: Sequence[float], fraction: float) -> float:
    """Return nearest-rank percentile from a non-empty sorted sequence."""
    if not sorted_values:
        return 0.0
    idx = max(0, math.ceil(len(sorted_values) * fraction) - 1)
    return float(sorted_values[idx])


def ci95_bounds(values: Sequence[float]) -> tuple[float, float]:
    """Return 95% confidence interval (low, high) for the sample mean."""
    if not values:
        return (0.0, 0.0)
    n = len(values)
    mean = sum(values) / n
    if n < 2:
        return (mean, mean)
    variance = sum((v - mean) ** 2 for v in values) / (n - 1)
    half_width = 1.96 * math.sqrt(variance / n)
    return (max(0.0, mean - half_width), mean + half_width)


def hardware_info() -> dict[str, Any]:
    """Collect host hardware summary matching ``competitive_run`` schema."""
    cpu = platform.processor() or platform.machine() or "unknown"
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.is_file():
        for line in cpuinfo.read_text(encoding="utf-8").splitlines():
            if line.startswith("model name") and ":" in line:
                cpu = line.split(":", 1)[1].strip()
                break
    ram_gib = 1.0
    meminfo = Path("/proc/meminfo")
    if meminfo.is_file():
        for line in meminfo.read_text(encoding="utf-8").splitlines():
            if line.startswith("MemTotal:"):
                ram_gib = round(int(line.split()[1]) / (1024 * 1024), 3)
                break
    return {
        "cpu": cpu,
        "cores": os.cpu_count() or 1,
        "ram_gib": ram_gib,
        "storage": "local filesystem",
        "gpu": "none",
    }


def deterministic_embedding(text: str, dim: int = 64) -> list[float]:
    """Compute a deterministic L2-normalized token-hash embedding for offline vector search."""
    vec = [0.0] * dim
    tokens = _TOKEN_RE.findall(text.lower())
    if not tokens:
        vec[0] = 1.0
        return vec
    for tok in tokens:
        digest = hashlib.blake2b(tok.encode("utf-8"), digest_size=8).digest()
        bucket = int.from_bytes(digest[:4], "little") % dim
        sign = 1.0 if (digest[4] & 1) == 0 else -1.0
        vec[bucket] += sign
    norm = math.sqrt(sum(v * v for v in vec))
    if norm <= 0.0:
        vec[0] = 1.0
        return vec
    return [v / norm for v in vec]


def validate_embedding_dim(items: Sequence[dict[str, Any]], *, default_dim: int) -> int:
    """Validate uniform positive length across any precomputed embeddings, else return ``default_dim``."""
    resolved: int | None = None
    for idx, item in enumerate(items):
        emb = item.get("embedding")
        if emb is None:
            continue
        dim = len(emb)
        if dim <= 0:
            raise ValueError(f"item[{idx}] has empty embedding dimension")
        if resolved is None:
            resolved = dim
        elif dim != resolved:
            raise ValueError(
                f"inconsistent embedding dimension at item[{idx}]: expected {resolved}, got {dim}"
            )
    return resolved if resolved is not None else default_dim


def resolve_vector_embed_mode(
    *,
    corpus_has_precomputed: int,
    corpus_total: int,
    query_has_precomputed: int,
    query_total: int,
    search_mode: str,
) -> str:
    """Summarize whether vector embeddings were precomputed, deterministic_hash, or mixed."""
    if search_mode == "fts":
        if corpus_total > 0 and corpus_has_precomputed == corpus_total:
            return "precomputed"
        if corpus_has_precomputed == 0:
            return "deterministic_hash"
        return "mixed"
    total = corpus_total + query_total
    pre = corpus_has_precomputed + query_has_precomputed
    if total > 0 and pre == total:
        return "precomputed"
    if pre == 0:
        return "deterministic_hash"
    return "mixed"


def normalize_corpus(raw: object, expected_items: int) -> list[dict[str, Any]]:
    """Validate and normalize Track 1 corpus items with revision_id and source_offset."""
    if not isinstance(raw, list) or len(raw) != expected_items:
        raise ValueError("corpus shape or item count differs from workload definition")
    normalized: list[dict[str, Any]] = []
    for idx, row in enumerate(raw):
        if not isinstance(row, dict):
            raise ValueError(f"corpus[{idx}] must be an object")
        doc_id = row.get("id")
        body = row.get("body") if "body" in row else row.get("text")
        if not isinstance(doc_id, str) or not doc_id or not isinstance(body, str):
            raise ValueError(f"corpus[{idx}] requires string id and body")
        revision_id = str(row.get("revision_id") or f"{doc_id}:rev-1")
        source_offset = int(row.get("source_offset", 0))
        scope = str(row.get("scope") or "default")
        kind = str(row.get("kind") or "doc")
        source_id = str(row.get("source_id") or f"track1:{scope}:{doc_id}")
        emb = row.get("embedding")
        if emb is not None:
            emb = [float(x) for x in emb]
        valid_from = row.get("valid_from")
        valid_until = row.get("valid_until", row.get("valid_to"))
        edges = row.get("edges")
        normalized.append(
            {
                "id": doc_id,
                "body": body,
                "revision_id": revision_id,
                "source_offset": source_offset,
                "scope": scope,
                "kind": kind,
                "source_id": source_id,
                "embedding": emb,
                "valid_from": int(valid_from) if valid_from is not None else None,
                "valid_until": int(valid_until) if valid_until is not None else None,
                "edges": list(edges) if isinstance(edges, list) else None,
            }
        )
    return normalized


def normalize_queries(raw: object, expected_queries: int) -> list[dict[str, Any]]:
    """Validate and normalize Track 1 query items."""
    if not isinstance(raw, list) or len(raw) != expected_queries:
        raise ValueError("queries shape or count differs from workload definition")
    normalized: list[dict[str, Any]] = []
    for idx, item in enumerate(raw):
        if isinstance(item, str) and item:
            normalized.append(
                {
                    "id": f"q{idx}",
                    "text": item,
                    "scope": None,
                    "kind": None,
                    "embedding": None,
                    "query_class": None,
                    "valid_as_of": None,
                    "seed_id": None,
                    "depth": None,
                    "expected_abstention": None,
                }
            )
            continue
        if isinstance(item, dict):
            qid = str(item.get("id") or f"q{idx}")
            text = item.get("text") if "text" in item else item.get("query")
            if not isinstance(text, str) or not text:
                raise ValueError(f"queries[{idx}] requires non-empty text")
            flt = item.get("filter") if isinstance(item.get("filter"), dict) else {}
            scope = item.get("scope") or flt.get("scope")
            kind = item.get("kind") or flt.get("kind")
            emb = item.get("embedding")
            if emb is not None:
                emb = [float(x) for x in emb]
            query_class = item.get("query_class")
            valid_as_of = item.get("valid_as_of", flt.get("valid_as_of"))
            seed_id = item.get("seed_id")
            depth = item.get("depth")
            exp_abs = item.get("expected_abstention", item.get("abstain"))
            normalized.append(
                {
                    "id": qid,
                    "text": text,
                    "scope": str(scope) if scope is not None else None,
                    "kind": str(kind) if kind is not None else None,
                    "embedding": emb,
                    "query_class": str(query_class) if query_class is not None else None,
                    "valid_as_of": int(valid_as_of) if valid_as_of is not None else None,
                    "seed_id": str(seed_id) if seed_id is not None else None,
                    "depth": int(depth) if depth is not None else None,
                    "expected_abstention": bool(exp_abs) if exp_abs is not None else None,
                }
            )
            continue
        raise ValueError(f"queries[{idx}] must be string or object")
    return normalized


_STRUCTURED_GOLD_KEYS = frozenset(
    {
        "relevant_ids",
        "required_ids",
        "doc_ids",
        "cited_ids",
        "expected_citations",
        "answer",
        "abstain",
        "expected_abstain",
        "expected_abstention",
        "relevance",
        "scope",
        "query_class",
        "valid_as_of",
        "historical_path",
    }
)


def normalize_gold(raw: object) -> dict[str, dict[str, Any]]:
    """Normalize gold references into a uniform per-query dictionary."""
    if not isinstance(raw, dict):
        raise ValueError("gold input must be a JSON object keyed by query id")
    out: dict[str, dict[str, Any]] = {}
    for qid, val in raw.items():
        if isinstance(val, str):
            abstain = val.strip() in {"", "INSUFFICIENT_EVIDENCE", "ABSTAIN"}
            out[str(qid)] = {
                "relevant_ids": [],
                "cited_ids": [],
                "answer": val,
                "abstain": abstain,
                "scope": None,
                "relevance": {},
                "query_class": None,
                "valid_as_of": None,
                "historical_path": [],
            }
        elif isinstance(val, list):
            rel = [str(x) for x in val]
            out[str(qid)] = {
                "relevant_ids": rel,
                "cited_ids": rel,
                "answer": "",
                "abstain": len(rel) == 0,
                "scope": None,
                "relevance": {doc_id: 1.0 for doc_id in rel},
                "query_class": None,
                "valid_as_of": None,
                "historical_path": [],
            }
        elif isinstance(val, dict):
            if (
                val
                and not any(k in _STRUCTURED_GOLD_KEYS for k in val)
                and all(
                    isinstance(v, (int, float)) and not isinstance(v, bool)
                    for v in val.values()
                )
            ):
                rel_map = {
                    str(doc_id): float(grade)
                    for doc_id, grade in val.items()
                    if float(grade) > 0.0
                }
                rel = list(rel_map.keys())
                out[str(qid)] = {
                    "relevant_ids": rel,
                    "cited_ids": list(rel),
                    "answer": "",
                    "abstain": len(rel) == 0,
                    "scope": None,
                    "relevance": rel_map,
                    "query_class": None,
                    "valid_as_of": None,
                    "historical_path": [],
                }
                continue
            rel_raw = (
                val.get("relevant_ids")
                or val.get("required_ids")
                or val.get("doc_ids")
                or []
            )
            rel = [str(x) for x in rel_raw]
            cited_raw = val.get("cited_ids") or val.get("expected_citations")
            cited = [str(x) for x in cited_raw] if cited_raw is not None else list(rel)
            ans = str(val.get("answer") or "")
            if (
                "abstain" in val
                or "expected_abstain" in val
                or "expected_abstention" in val
            ):
                abstain = bool(
                    val.get(
                        "abstain",
                        val.get("expected_abstain", val.get("expected_abstention")),
                    )
                )
            elif ans:
                abstain = ans.strip() in {"INSUFFICIENT_EVIDENCE", "ABSTAIN"}
            else:
                abstain = len(rel) == 0
            rel_map_raw = val.get("relevance")
            rel_map = (
                {str(k): float(v) for k, v in rel_map_raw.items()}
                if isinstance(rel_map_raw, dict)
                else {doc_id: 1.0 for doc_id in rel}
            )
            scope = val.get("scope")
            query_class = val.get("query_class")
            valid_as_of = val.get("valid_as_of")
            hist_path = val.get("historical_path")
            out[str(qid)] = {
                "relevant_ids": rel,
                "cited_ids": cited,
                "answer": ans,
                "abstain": abstain,
                "scope": str(scope) if scope is not None else None,
                "relevance": rel_map,
                "query_class": str(query_class) if query_class is not None else None,
                "valid_as_of": int(valid_as_of) if valid_as_of is not None else None,
                "historical_path": (
                    [str(x) for x in hist_path] if isinstance(hist_path, list) else []
                ),
            }
        else:
            raise ValueError(f"unsupported gold entry for {qid!r}")
    return out


def _ndcg_at_k(
    retrieved_ids: Sequence[str], relevance: dict[str, float], k: int = 10
) -> float:
    if not relevance:
        return 1.0 if not retrieved_ids else 0.0
    dcg = 0.0
    for rank, doc_id in enumerate(retrieved_ids[:k], start=1):
        gain = relevance.get(doc_id, 0.0)
        if gain > 0.0:
            dcg += gain / math.log2(rank + 1)
    ideal_gains = sorted((g for g in relevance.values() if g > 0.0), reverse=True)[:k]
    idcg = sum(g / math.log2(rank + 1) for rank, g in enumerate(ideal_gains, start=1))
    return dcg / idcg if idcg > 0.0 else 0.0


def _token_f1(prediction: str, gold: str) -> float:
    pred_toks = _TOKEN_RE.findall(prediction.lower())
    gold_toks = _TOKEN_RE.findall(gold.lower())
    if not pred_toks and not gold_toks:
        return 1.0
    if not pred_toks or not gold_toks:
        return 0.0
    gold_counts: dict[str, int] = {}
    for tok in gold_toks:
        gold_counts[tok] = gold_counts.get(tok, 0) + 1
    overlap = 0
    for tok in pred_toks:
        if gold_counts.get(tok, 0) > 0:
            overlap += 1
            gold_counts[tok] -= 1
    if overlap == 0:
        return 0.0
    prec = overlap / len(pred_toks)
    rec = overlap / len(gold_toks)
    return 2.0 * prec * rec / (prec + rec)


def _fts5_query(text: str) -> str | None:
    tokens = _TOKEN_RE.findall(text)
    if not tokens:
        return None
    return " OR ".join(f'"{tok}"' for tok in tokens)


def evaluate_track1_run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None,
    product_version: str,
    ingest_fn: Callable[[list[dict[str, Any]]], float],
    search_fn: Callable[[dict[str, Any], int], list[dict[str, Any]]],
    storage_bytes_fn: Callable[[], int],
    extra_summary: dict[str, Any] | Callable[[], dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """Execute standard Track 1 warmup, timed queries, scoring, and result packaging."""
    artifact_root = Path(artifact_root)
    artifact_root.mkdir(parents=True, exist_ok=True)
    workload = definition["workload"]
    measurement = definition["measurement"]
    settings = definition["settings"]
    scoreboard = definition["scoreboard"]
    top_k = int(workload["top_k"])
    abstain_min_score = settings.get("abstain_min_score")
    min_score = float(abstain_min_score) if abstain_min_score is not None else None

    corpus = normalize_corpus(
        json.loads(inputs["corpus"].read_text(encoding="utf-8")),
        int(workload["items"]),
    )
    queries = normalize_queries(
        json.loads(inputs["queries"].read_text(encoding="utf-8")),
        int(workload["queries"]),
    )
    gold = (
        normalize_gold(json.loads(inputs["gold"].read_text(encoding="utf-8")))
        if "gold" in inputs
        else {}
    )

    ingest_started = time.perf_counter()
    ingest_s = ingest_fn(corpus)
    ingest_to_ready_ms = (time.perf_counter() - ingest_started) * 1000.0
    if ingest_s <= 0.0:
        ingest_s = ingest_to_ready_ms / 1000.0

    # Warmup pass before timed repetitions
    for q in queries:
        _ = search_fn(q, top_k)

    rng = random.Random(int(measurement["seed"]))
    timings_ms: list[float] = []
    per_query_hits: dict[str, list[dict[str, Any]]] = {}

    measured_started = time.perf_counter()
    for rep in range(int(measurement["repetitions"])):
        order = list(range(len(queries)))
        rng.shuffle(order)
        for idx in order:
            q = queries[idx]
            t0 = time.perf_counter_ns()
            hits = search_fn(q, top_k)
            timings_ms.append((time.perf_counter_ns() - t0) / 1_000_000.0)
            if rep == 0:
                per_query_hits[q["id"]] = hits
    measured_s = max(time.perf_counter() - measured_started, 1e-9)

    ordered_ms = sorted(timings_ms)
    ci_low, ci_high = ci95_bounds(timings_ms)

    budget_cfg = context.get("budget") if isinstance(context, dict) else None
    client = (
        _common.ReaderJudgeClient(budget_cfg)
        if scoreboard == "answer" or budget_cfg is not None
        else None
    )
    ckpt_store: _common.CheckpointStore | None = None
    if scoreboard == "answer" and client is not None:
        ckpt_root = (
            context.get("checkpoint_root")
            if isinstance(context, dict) and context.get("checkpoint_root")
            else artifact_root / "checkpoints"
        )
        ckpt_store = _common.CheckpointStore(
            ckpt_root,
            filename="answer_checkpoints.jsonl",
            identity=_common.build_checkpoint_identity(
                adapter=str(definition.get("product", {}).get("name") or "track1"),
                definition=definition,
                inputs=inputs,
                model=client.model,
                dry_run=client.dry_run,
            ),
        )
        client.attach_checkpoint_store(ckpt_store)

    # Retrieval & scope metrics
    recall5_vals: list[float] = []
    recall10_vals: list[float] = []
    ndcg10_vals: list[float] = []
    mrr_vals: list[float] = []
    complete_support_vals: list[float] = []
    complete_ev_vals: list[float] = []
    exact_cite_vals: list[float] = []
    pred_abstain_flags: list[bool] = []
    gold_abstain_flags: list[bool] = []
    scope_violations = 0
    class_counts: dict[str, int] = {}

    # Answer metrics
    acc_vals: list[float] = []
    f1_vals: list[float] = []
    grounded_vals: list[float] = []
    attribution_vals: list[float] = []
    temporal_vals: list[float] = []
    answer_latencies_ms: list[float] = []
    judge_latencies_ms: list[float] = []
    judged_records: list[dict[str, Any]] = []

    for q in queries:
        qid = q["id"]
        q_class = q.get("query_class")
        if q_class:
            class_counts[str(q_class)] = class_counts.get(str(q_class), 0) + 1
        hits = per_query_hits.get(qid, [])
        if min_score is not None:
            hits = [h for h in hits if float(h.get("score", 0.0)) >= min_score]
        retrieved_ids = [str(h["id"]) for h in hits]
        retrieved_set = set(retrieved_ids)
        g = gold.get(qid, {})
        allowed_scope = q.get("scope") or g.get("scope")
        if allowed_scope is not None:
            returned_scopes = [str(h.get("scope", "default")) for h in hits]
            scope_violations += _common.scope_isolation_violations(
                returned_scopes, str(allowed_scope)
            )

        required_ids: list[str] = list(g.get("relevant_ids", []))
        expected_cited: list[str] = list(g.get("cited_ids", required_ids))
        gold_abstain = bool(
            g.get("abstain", False)
            or q.get("expected_abstention") is True
            or (q_class == "missing-evidence abstention" and not required_ids)
        )
        pred_abstain = len(retrieved_ids) == 0

        if required_ids:
            req_set = set(required_ids)
            r5 = len(req_set & set(retrieved_ids[:5])) / len(req_set)
            r10 = len(req_set & set(retrieved_ids[:10])) / len(req_set)
            rr = 0.0
            for rank, doc_id in enumerate(retrieved_ids, start=1):
                if doc_id in req_set:
                    rr = 1.0 / rank
                    break
            cs10 = 1.0 if req_set.issubset(set(retrieved_ids[:10])) else 0.0
        else:
            r5 = 1.0 if pred_abstain == gold_abstain else 0.0
            r10 = r5
            rr = 1.0 if pred_abstain and gold_abstain else 0.0
            cs10 = r5

        recall5_vals.append(r5)
        recall10_vals.append(r10)
        ndcg10_vals.append(
            _ndcg_at_k(retrieved_ids, g.get("relevance", {}), k=10)
            if required_ids
            else (1.0 if pred_abstain == gold_abstain else 0.0)
        )
        mrr_vals.append(rr)
        complete_support_vals.append(cs10)
        complete_ev_vals.append(
            _common.complete_evidence_recall(retrieved_ids, required_ids)
            if not gold_abstain
            else (1.0 if pred_abstain else 0.0)
        )

        if scoreboard == "answer" and client is not None:
            cached = ckpt_store.get(qid) if ckpt_store is not None and ckpt_store.is_done(qid) else None
            if cached is not None and isinstance(cached.get("payload"), dict):
                payload = cached["payload"]
                ans = payload["ans"]
                judged = payload["judged"]
                ans_ms = float(payload.get("answer_ms", 0.0))
                jdg_ms = float(payload.get("judge_ms", 0.0))
            else:
                try:
                    t_ans0 = time.perf_counter_ns()
                    ans = client.answer(q["text"], hits, item_id=qid)
                    ans_ms = (time.perf_counter_ns() - t_ans0) / 1_000_000.0

                    t_jdg0 = time.perf_counter_ns()
                    judged = client.judge(
                        q["text"],
                        ans["answer"],
                        g,
                        item_id=qid,
                        evidence=hits,
                        cited_ids=ans.get("cited_ids"),
                    )
                    jdg_ms = (time.perf_counter_ns() - t_jdg0) / 1_000_000.0
                except (_common.BudgetExceededError, _common.UnboundedSpendingError) as exc:
                    if ckpt_store is not None:
                        ckpt_store.reload_spend_ledger()
                        totals = ckpt_store.totals()
                    else:
                        totals = client.usage_summary()
                    blocked_reason = _common.blocked_reason_for_spend_error(exc)
                    summary_path = artifact_root / "summary.json"
                    summary_path.parent.mkdir(parents=True, exist_ok=True)
                    summary_path.write_text(
                        json.dumps(
                            {
                                "schema_version": "competitive.track1-detail.v1",
                                "scoreboard": scoreboard,
                                "search_mode": workload["search_mode"],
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
                        "reason": blocked_reason,
                        "observed": None,
                        "metrics": {},
                        "source": {
                            "url": definition["evidence"]["reference_url"],
                            "locator": str(summary_path),
                            "sha256": digest_file(summary_path),
                        },
                        "comparability": "context_only",
                    }

                if ckpt_store is not None:
                    ckpt_store.record(
                        qid,
                        {
                            "ans": ans,
                            "judged": judged,
                            "answer_ms": ans_ms,
                            "judge_ms": jdg_ms,
                        },
                        cost_usd=float(ans.get("cost_usd", 0.0))
                        + float(judged.get("cost_usd", 0.0)),
                        prompt_tokens=int(ans.get("prompt_tokens", 0))
                        + int(judged.get("prompt_tokens", 0)),
                        completion_tokens=int(ans.get("completion_tokens", 0))
                        + int(judged.get("completion_tokens", 0)),
                        tool_calls=2,
                    )

            answer_latencies_ms.append(ans_ms)
            judge_latencies_ms.append(jdg_ms)
            if isinstance(judged, dict):
                judged_records.append(judged)

            raw_cited = ans.get("cited_ids", [])
            cited_pred = (
                [str(cid) for cid in raw_cited if str(cid) in retrieved_set]
                if isinstance(raw_cited, list)
                else []
            )
            pred_abstain = bool(ans.get("abstained", len(retrieved_ids) == 0))

            acc_vals.append(1.0 if judged["correct"] else 0.0)
            f1_vals.append(
                1.0
                if (pred_abstain and gold_abstain)
                else _token_f1(str(ans["answer"]), str(g.get("answer", "")))
            )
            grounded_vals.append(1.0 if judged["grounded"] else 0.0)
            attribution_vals.append(1.0 if judged["attributed"] else 0.0)
            temporal_vals.append(
                1.0 if judged.get("temporal_correct", judged["correct"]) else 0.0
            )
        else:
            cited_pred = (
                []
                if pred_abstain
                else (
                    [str(h["id"]) for h in hits if h.get("cited")]
                    or retrieved_ids[:1]
                )
            )

        exact_cite_vals.append(
            _common.exact_citation_accuracy(cited_pred, expected_cited)
        )
        pred_abstain_flags.append(pred_abstain)
        gold_abstain_flags.append(gold_abstain)

    n_q = max(1, len(queries))
    abs_prec = _common.abstention_precision(pred_abstain_flags, gold_abstain_flags)
    abs_rec = _common.abstention_recall(pred_abstain_flags, gold_abstain_flags)
    abs_f1 = _common.abstention_f1(pred_abstain_flags, gold_abstain_flags)

    if scoreboard == "latency_capacity":
        metrics: dict[str, float | int] = {
            "p50_ms": percentile(ordered_ms, 0.50),
            "p95_ms": percentile(ordered_ms, 0.95),
            "p99_ms": percentile(ordered_ms, 0.99),
            "ci95_low_ms": ci_low,
            "ci95_high_ms": ci_high,
            "queries_per_s": len(timings_ms) / measured_s,
            "ingest_items_per_s": len(corpus) / max(ingest_s, 1e-9),
            "ingest_to_ready_ms": ingest_to_ready_ms,
            "ready_to_search_ms": ingest_s * 1000.0,
            "peak_rss_mib": _common.peak_rss_mib(),
            "storage_mib": storage_bytes_fn() / (1024.0 * 1024.0),
        }
    elif scoreboard == "retrieval":
        metrics = {
            "recall_at_5": sum(recall5_vals) / n_q,
            "recall_at_10": sum(recall10_vals) / n_q,
            "ndcg_at_10": sum(ndcg10_vals) / n_q,
            "mrr": sum(mrr_vals) / n_q,
            "negative_abstention": abs_rec,
            "complete_support_at_10": sum(complete_support_vals) / n_q,
            "complete_evidence_recall": sum(complete_ev_vals) / n_q,
            "exact_citation_accuracy": sum(exact_cite_vals) / n_q,
            "abstention_precision": abs_prec,
            "abstention_recall": abs_rec,
            "abstention_f1": abs_f1,
            "scope_isolation_violations": scope_violations,
        }
    elif scoreboard == "answer":
        usage = (
            ckpt_store.totals()
            if ckpt_store is not None
            else (
                client.usage_summary()
                if client is not None
                else {"cost_usd": 0.0, "total_tokens": 0}
            )
        )
        verified_count = max(1, sum(1 for v in acc_vals if v > 0.0))
        metrics = {
            "accuracy": sum(acc_vals) / n_q,
            "f1": sum(f1_vals) / n_q,
            "grounded_rate": sum(grounded_vals) / n_q,
            "attribution_rate": sum(attribution_vals) / n_q,
            "temporal_correctness": sum(temporal_vals) / n_q,
            "exact_citation_accuracy": sum(exact_cite_vals) / n_q,
            "abstention_precision": abs_prec,
            "abstention_recall": abs_rec,
            "abstention_f1": abs_f1,
            "cost_usd": float(usage["cost_usd"]),
            "tokens_per_verified_answer": float(usage["total_tokens"]) / verified_count,
            "tool_calls_per_verified_answer": float(len(queries)) / verified_count,
            "p50_ms": percentile(ordered_ms, 0.50),
            "p95_ms": percentile(ordered_ms, 0.95),
            "answer_ms": sum(answer_latencies_ms) / max(1, len(answer_latencies_ms)),
            "judge_ms": sum(judge_latencies_ms) / max(1, len(judge_latencies_ms)),
        }
    else:
        raise ValueError(f"unsupported scoreboard: {scoreboard!r}")

    if isinstance(context, dict) and isinstance(context.get("output_metrics"), list):
        requested = list(context["output_metrics"])
        metrics = {k: metrics[k] for k in requested if k in metrics}

    summary_payload: dict[str, Any] = {
        "schema_version": "competitive.track1-detail.v1",
        "scoreboard": scoreboard,
        "search_mode": workload["search_mode"],
        "queries_evaluated": len(queries),
        "scope_isolation_violations": scope_violations,
        "peak_rss_mib": _common.peak_rss_mib(),
        "latency_ms": timings_ms,
    }
    if class_counts:
        summary_payload["query_classes"] = class_counts
    if scoreboard == "answer" and client is not None:
        summary_payload["cost_usd"] = float(usage["cost_usd"])
        summary_payload["totals"] = usage
        summary_payload.update(
            _common.summarize_judge_methodology(judged_records, dry_run=client.dry_run)
        )
    if extra_summary:
        resolved_extra = extra_summary() if callable(extra_summary) else extra_summary
        summary_payload.update(resolved_extra)

    summary_path = artifact_root / "summary.json"
    summary_path.write_text(
        json.dumps(summary_payload, indent=2, allow_nan=False) + "\n",
        encoding="utf-8",
    )

    return {
        "schema_version": "competitive.result.v1",
        "case_id": definition["case_id"],
        "config_sha256": _lib.config_sha256(definition),
        "status": "complete",
        "reason": None,
        "observed": {
            "product_version": definition["product"]["version"],
            **hardware_info(),
            "settings": settings,
            "workload": workload,
            "measurement": measurement,
            "queries_completed": len(timings_ms),
            "errors": 0,
        },
        "metrics": metrics,
        "source": {
            "url": definition["evidence"]["reference_url"],
            "locator": str(summary_path),
            "sha256": digest_file(summary_path),
        },
        "comparability": "candidate_match",
    }


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 1 SQLite FTS5 benchmark cell."""
    workload = definition["workload"]
    if workload["search_mode"] != "fts":
        raise ValueError(f"sqlite_fts5 only supports search_mode='fts', got {workload['search_mode']!r}")

    artifact_root = Path(artifact_root)
    artifact_root.mkdir(parents=True, exist_ok=True)
    db_path = artifact_root / "sqlite_fts5.db"
    if db_path.exists():
        db_path.unlink()

    conn = sqlite3.connect(str(db_path))
    conn.row_factory = sqlite3.Row
    try:
        conn.execute(
            """
            CREATE TABLE documents (
                doc_id TEXT PRIMARY KEY,
                body TEXT NOT NULL,
                revision_id TEXT NOT NULL,
                source_offset INTEGER NOT NULL,
                scope TEXT NOT NULL,
                kind TEXT NOT NULL
            )
            """
        )
        conn.execute(
            """
            CREATE VIRTUAL TABLE documents_fts USING fts5(
                doc_id UNINDEXED,
                body,
                revision_id UNINDEXED,
                source_offset UNINDEXED,
                scope UNINDEXED,
                kind UNINDEXED
            )
            """
        )

        def _ingest(corpus: list[dict[str, Any]]) -> float:
            t0 = time.perf_counter()
            with conn:
                conn.executemany(
                    """
                    INSERT INTO documents (doc_id, body, revision_id, source_offset, scope, kind)
                    VALUES (?, ?, ?, ?, ?, ?)
                    """,
                    [
                        (
                            d["id"],
                            d["body"],
                            d["revision_id"],
                            d["source_offset"],
                            d["scope"],
                            d["kind"],
                        )
                        for d in corpus
                    ],
                )
                conn.executemany(
                    """
                    INSERT INTO documents_fts (doc_id, body, revision_id, source_offset, scope, kind)
                    VALUES (?, ?, ?, ?, ?, ?)
                    """,
                    [
                        (
                            d["id"],
                            d["body"],
                            d["revision_id"],
                            d["source_offset"],
                            d["scope"],
                            d["kind"],
                        )
                        for d in corpus
                    ],
                )
            return time.perf_counter() - t0

        def _search(query: dict[str, Any], top_k: int) -> list[dict[str, Any]]:
            fts_q = _fts5_query(query["text"])
            if fts_q is None:
                return []
            clauses = ["documents_fts MATCH ?"]
            params: list[Any] = [fts_q]
            if query.get("scope") is not None:
                clauses.append("d.scope = ?")
                params.append(query["scope"])
            if query.get("kind") is not None:
                clauses.append("d.kind = ?")
                params.append(query["kind"])
            params.append(top_k)
            sql = f"""
                SELECT d.doc_id, d.body, d.revision_id, d.source_offset, d.scope, d.kind,
                       -bm25(documents_fts) AS score
                FROM documents_fts
                JOIN documents d ON d.doc_id = documents_fts.doc_id
                WHERE {' AND '.join(clauses)}
                ORDER BY bm25(documents_fts) ASC, d.doc_id ASC
                LIMIT ?
            """
            rows = conn.execute(sql, params).fetchall()
            return [
                {
                    "id": str(r["doc_id"]),
                    "body": str(r["body"]),
                    "revision_id": str(r["revision_id"]),
                    "source_offset": int(r["source_offset"]),
                    "scope": str(r["scope"]),
                    "kind": str(r["kind"]),
                    "score": float(r["score"]),
                }
                for r in rows
            ]

        def _storage_bytes() -> int:
            return sum(
                p.stat().st_size for p in artifact_root.glob("sqlite_fts5.db*") if p.is_file()
            )

        return evaluate_track1_run(
            definition,
            inputs,
            artifact_root,
            context=context,
            product_version=f"sqlite3-{sqlite3.sqlite_version}",
            ingest_fn=_ingest,
            search_fn=_search,
            storage_bytes_fn=_storage_bytes,
            extra_summary={"sqlite_version": sqlite3.sqlite_version},
        )
    finally:
        conn.close()
