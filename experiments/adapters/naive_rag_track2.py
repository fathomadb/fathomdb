"""Track 2 dense top-k chunk retrieval baseline adapter (competitive.adapter.v1)."""

from __future__ import annotations

import hashlib
import json
import math
import os
import platform
import re
import time
import zlib
from pathlib import Path
from typing import Any

from experiments import _lib
from experiments.adapters import _common


_WORD_RE = re.compile(r"[a-z0-9]+")
_DIM = 128


def _digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _percentile(sorted_values: list[float], fraction: float) -> float:
    if not sorted_values:
        return 0.0
    return sorted_values[max(0, math.ceil(len(sorted_values) * fraction) - 1)]


def _hardware() -> dict[str, Any]:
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


def _tokens(text: str) -> list[str]:
    return _WORD_RE.findall(text.lower())


def _deterministic_embed(text: str, dim: int = _DIM) -> list[float]:
    """Pure-Python deterministic L2-normalized dense embedding for $0 dry-run."""
    vec = [0.0] * dim
    toks = _tokens(text)
    if not toks:
        return vec
    for tok in toks:
        h = zlib.crc32(tok.encode("utf-8"))
        idx = h % dim
        sign = 1.0 if ((h >> 8) & 1) == 0 else -1.0
        vec[idx] += sign
        # Add bigram/character-trigram hashing for smoother matching
        if len(tok) >= 3:
            for i in range(len(tok) - 2):
                tri = tok[i : i + 3]
                th = zlib.crc32(tri.encode("utf-8"))
                vec[th % dim] += 0.25 if ((th >> 8) & 1) == 0 else -0.25
    norm = math.sqrt(sum(v * v for v in vec))
    if norm > 0.0:
        inv = 1.0 / norm
        vec = [v * inv for v in vec]
    return vec


def _cosine(a: list[float], b: list[float]) -> float:
    return sum(x * y for x, y in zip(a, b, strict=True))


def _token_f1(prediction: str, gold: str) -> float:
    pred_toks = _tokens(prediction)
    gold_toks = _tokens(gold)
    if not pred_toks and not gold_toks:
        return 1.0
    if not pred_toks or not gold_toks:
        return 0.0
    pred_counts: dict[str, int] = {}
    for t in pred_toks:
        pred_counts[t] = pred_counts.get(t, 0) + 1
    gold_counts: dict[str, int] = {}
    for t in gold_toks:
        gold_counts[t] = gold_counts.get(t, 0) + 1
    overlap = sum(min(pred_counts[t], gold_counts.get(t, 0)) for t in pred_counts)
    if overlap == 0:
        return 0.0
    prec = overlap / len(pred_toks)
    rec = overlap / len(gold_toks)
    return 2.0 * prec * rec / (prec + rec)


def _normalize_corpus(
    corpus_path: Path, sessions_path: Path | None = None
) -> list[dict[str, Any]]:
    raw = json.loads(corpus_path.read_text(encoding="utf-8"))
    if isinstance(raw, dict):
        for key in ("documents", "items", "corpus", "sessions"):
            if isinstance(raw.get(key), list):
                raw = raw[key]
                break
    docs: list[dict[str, Any]] = []
    if isinstance(raw, list):
        for idx, row in enumerate(raw):
            if isinstance(row, str):
                docs.append({"id": f"doc-{idx}", "body": row})
                continue
            if not isinstance(row, dict):
                continue
            doc_id = str(
                row.get("id")
                or row.get("doc_id")
                or row.get("turn_id")
                or row.get("chunk_id")
                or f"doc-{idx}"
            )
            body = str(
                row.get("body") or row.get("text") or row.get("content") or row.get("dialogue") or ""
            )
            docs.append(
                {
                    "id": doc_id,
                    "body": body,
                    "session_id": row.get("session_id"),
                    "timestamp": row.get("timestamp") or row.get("date") or row.get("created_at"),
                    "user_id": row.get("user_id") or row.get("scope"),
                    "scope": row.get("scope") or row.get("user_id"),
                }
            )
    if sessions_path is not None and sessions_path.is_file():
        s_raw = json.loads(sessions_path.read_text(encoding="utf-8"))
        if isinstance(s_raw, list):
            seen_ids = {d["id"] for d in docs}
            for s_idx, sess in enumerate(s_raw):
                if not isinstance(sess, dict):
                    continue
                sid = str(sess.get("session_id") or sess.get("id") or f"sess-{s_idx}")
                ts = sess.get("timestamp") or sess.get("date")
                turns = sess.get("turns")
                if isinstance(turns, list):
                    for t_idx, turn in enumerate(turns):
                        if not isinstance(turn, dict):
                            continue
                        tid = str(turn.get("id") or turn.get("turn_id") or f"{sid}-t{t_idx}")
                        if tid in seen_ids:
                            continue
                        seen_ids.add(tid)
                        docs.append(
                            {
                                "id": tid,
                                "body": str(turn.get("body") or turn.get("text") or turn.get("content") or ""),
                                "session_id": sid,
                                "timestamp": turn.get("timestamp") or ts,
                                "user_id": turn.get("user_id") or turn.get("scope") or sess.get("user_id") or sess.get("scope"),
                            }
                        )
    return docs


def _normalize_queries(queries_path: Path) -> list[dict[str, Any]]:
    raw = json.loads(queries_path.read_text(encoding="utf-8"))
    if not isinstance(raw, list):
        raise ValueError("queries input must be a JSON array")
    out: list[dict[str, Any]] = []
    for idx, row in enumerate(raw):
        if isinstance(row, str):
            out.append({"id": f"q-{idx}", "text": row, "category": "factoid"})
        elif isinstance(row, dict):
            qid = str(row.get("id") or row.get("question_id") or row.get("qid") or f"q-{idx}")
            text = str(row.get("text") or row.get("question") or row.get("query") or "")
            cat = str(row.get("category") or row.get("question_type") or row.get("type") or "factoid")
            out.append(
                {
                    "id": qid,
                    "text": text,
                    "category": cat,
                    "user_id": row.get("user_id") or row.get("scope"),
                    "scope": row.get("scope") or row.get("user_id"),
                    "as_of": row.get("as_of") or row.get("timestamp"),
                }
            )
    return out


def _normalize_gold(gold_path: Path) -> dict[str, dict[str, Any]]:
    raw = json.loads(gold_path.read_text(encoding="utf-8"))
    out: dict[str, dict[str, Any]] = {}
    if isinstance(raw, dict):
        for k, v in raw.items():
            if isinstance(v, dict):
                out[str(k)] = v
            else:
                out[str(k)] = {"answer": str(v)}
    elif isinstance(raw, list):
        for idx, row in enumerate(raw):
            if isinstance(row, dict):
                qid = str(row.get("id") or row.get("question_id") or row.get("qid") or f"q-{idx}")
                out[qid] = row
    return out


def _chunk_documents(
    docs: list[dict[str, Any]], chunk_size: int, chunk_overlap: int
) -> list[dict[str, Any]]:
    chunks: list[dict[str, Any]] = []
    step = max(1, chunk_size - chunk_overlap)
    for doc in docs:
        body = doc["body"]
        if len(body) <= chunk_size:
            chunks.append({**doc, "chunk_id": f"{doc['id']}#0"})
            continue
        start = 0
        c_idx = 0
        while start < len(body):
            piece = body[start : start + chunk_size]
            chunks.append(
                {
                    **doc,
                    "body": piece,
                    "chunk_id": f"{doc['id']}#{c_idx}",
                }
            )
            if start + chunk_size >= len(body):
                break
            start += step
            c_idx += 1
    return chunks


def _is_temporal_category(category: str) -> bool:
    low = category.lower()
    return "temporal" in low or low == "2"


def _aggregate_answer_metrics(
    item_results: list[dict[str, Any]],
    totals: dict[str, float | int],
) -> dict[str, float]:
    n = len(item_results)
    if n == 0:
        raise ValueError("no query results to aggregate")
    accuracy = sum(1 for r in item_results if r["correct"]) / n
    f1 = sum(float(r["f1"]) for r in item_results) / n
    grounded_rate = sum(1 for r in item_results if r["grounded"]) / n
    attribution_rate = sum(1 for r in item_results if r["attributed"]) / n
    temporal_items = [r for r in item_results if _is_temporal_category(str(r.get("category", "")))]
    temporal_pool = temporal_items if temporal_items else item_results
    temporal_correctness = sum(1 for r in temporal_pool if r["temporal_correct"]) / len(temporal_pool)

    total_latencies = sorted(float(r["total_ms"]) for r in item_results)
    answer_ms = sum(float(r["answer_ms"]) for r in item_results) / n
    judge_ms = sum(float(r["judge_ms"]) for r in item_results) / n
    verified_count = sum(1 for r in item_results if r["correct"] and r["grounded"])
    total_tokens = float(totals.get("total_tokens", 0))
    total_tool_calls = float(totals.get("tool_calls", 0))

    return {
        "accuracy": accuracy,
        "f1": f1,
        "grounded_rate": grounded_rate,
        "attribution_rate": attribution_rate,
        "temporal_correctness": temporal_correctness,
        "cost_usd": float(totals.get("cost_usd", 0.0)),
        "p50_ms": _percentile(total_latencies, 0.50),
        "p95_ms": _percentile(total_latencies, 0.95),
        "answer_ms": answer_ms,
        "judge_ms": judge_ms,
        "tokens_per_verified_answer": (total_tokens / verified_count) if verified_count > 0 else 0.0,
        "tool_calls_per_verified_answer": (total_tool_calls / verified_count) if verified_count > 0 else 0.0,
    }


def _aggregate_per_class_metrics(
    item_results: list[dict[str, Any]],
) -> dict[str, dict[str, float | int]]:
    """Aggregate per-class recall, accuracy, temporal accuracy, latency, and cost per verified answer."""
    grouped: dict[str, list[dict[str, Any]]] = {}
    for row in item_results:
        cat = str(row.get("category") or "factoid")
        grouped.setdefault(cat, []).append(row)
    out: dict[str, dict[str, float | int]] = {}
    for cat, items in sorted(grouped.items()):
        n = len(items)
        latencies = sorted(float(r.get("total_ms", 0.0)) for r in items)
        verified = sum(1 for r in items if r.get("correct") and r.get("grounded"))
        total_cost = sum(float(r.get("cost_usd", 0.0)) for r in items)
        out[cat] = {
            "count": n,
            "recall": sum(float(r.get("recall", 0.0)) for r in items) / n,
            "accuracy": sum(1 for r in items if r.get("correct")) / n,
            "temporal_accuracy": sum(1 for r in items if r.get("temporal_correct")) / n,
            "p50_ms": _percentile(latencies, 0.50),
            "cost_per_verified_answer": (total_cost / verified) if verified > 0 else 0.0,
        }
    return out


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run the Track 2 dense top-k chunk retrieval baseline."""
    if definition["scoreboard"] != "answer":
        raise ValueError("naive_rag_track2 only supports scoreboard='answer'")
    ctx = context if context is not None else json.loads(os.environ.get("FATHOMDB_ADAPTER_CONTEXT", "{}"))
    budget = ctx.get("budget")
    client = _common.ReaderJudgeClient(budget)
    ckpt_root = ctx.get("checkpoint_root") or (Path(artifact_root) / "checkpoints")
    store = _common.CheckpointStore(
        ckpt_root,
        identity=_common.build_checkpoint_identity(
            adapter="naive_rag_track2",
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
    chunk_size = int(settings.get("chunk_size", 512))
    chunk_overlap = int(settings.get("chunk_overlap", 64))
    min_score = float(settings.get("min_score", 0.05))

    docs = _normalize_corpus(inputs["corpus"], inputs.get("sessions"))
    queries = _normalize_queries(inputs["queries"])
    gold_map = _normalize_gold(inputs["gold"])
    chunks = _chunk_documents(docs, chunk_size=chunk_size, chunk_overlap=chunk_overlap)

    use_st = (
        not client.dry_run
        and settings.get("embedder", "auto") != "deterministic"
    )
    st_model: Any = None
    if use_st:
        from sentence_transformers import SentenceTransformer

        model_name = str(settings.get("embed_model", "all-MiniLM-L6-v2"))
        st_model = SentenceTransformer(model_name)

    def _embed(text: str) -> list[float]:
        if st_model is not None:
            vec = st_model.encode([text], normalize_embeddings=True)[0]
            return [float(x) for x in vec]
        return _deterministic_embed(text)

    chunk_vecs = [_embed(c["body"]) for c in chunks]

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
            q_vec = _embed(q["text"])
            q_scope = q.get("scope") or q.get("user_id")
            scored = sorted(
                (
                    (_cosine(q_vec, c_vec), c)
                    for c_vec, c in zip(chunk_vecs, chunks, strict=True)
                    if q_scope is None
                    or (c.get("scope") or c.get("user_id")) in {None, q_scope}
                ),
                key=lambda pair: pair[0],
                reverse=True,
            )
            evidence = [c for score, c in scored[:top_k] if score >= min_score]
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
                Path(artifact_root).mkdir(parents=True, exist_ok=True)
                summary_path = Path(artifact_root) / "summary.json"
                summary_path.write_text(
                    json.dumps(
                        {
                            "schema_version": "competitive.track2-detail.v1",
                            "adapter": "naive_rag_track2",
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
            retrieved_ids = [str(ev.get("id") or ev.get("doc_id") or "") for ev in evidence]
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
            item_prompt_tok = int(ans["prompt_tokens"]) + int(judged["prompt_tokens"])
            item_comp_tok = int(ans["completion_tokens"]) + int(judged["completion_tokens"])
            store.record(
                item_id,
                payload,
                cost_usd=item_cost,
                prompt_tokens=item_prompt_tok,
                completion_tokens=item_comp_tok,
                tool_calls=1,
            )
            item_results.append(payload)
            executed_count += 1

    totals = store.totals()
    metrics = _common.filter_output_metrics(_aggregate_answer_metrics(item_results, totals), ctx)
    Path(artifact_root).mkdir(parents=True, exist_ok=True)
    summary_path = Path(artifact_root) / "summary.json"
    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track2-detail.v1",
                "adapter": "naive_rag_track2",
                "dry_run": client.dry_run,
                **_common.summarize_judge_methodology(item_results, dry_run=client.dry_run),
                "chunks": len(chunks),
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
