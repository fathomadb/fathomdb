"""Track 3 graph + temporal competitive adapter for HippoRAG2 (isolated venv bridge)."""

from __future__ import annotations

import hashlib
import json
import os
import statistics
import subprocess
import time
from pathlib import Path
from typing import Any

from experiments import _lib
from experiments.adapters import _common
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


DEFAULT_HIPPORAG_PYTHON = Path("/mnt/data/fathomdb-hipporag-venv/bin/python")
_FORBIDDEN_SETTINGS_KEYS = frozenset(
    {"hipporag_python", "venv_path", "python_bin", "python_path", "fathomdb_bin"}
)

_BRIDGE_SCRIPT = r"""
import contextlib
import importlib.metadata
import json
import os
import sys
import time
from pathlib import Path

payload = json.loads(sys.stdin.read())
try:
    with contextlib.redirect_stdout(sys.stderr):
        import hipporag  # noqa: F401
    version = importlib.metadata.version("hipporag")
except Exception:
    version = "unknown"

nodes = payload["nodes"]
edges = payload["edges"]
queries = payload["queries"]
dry_run = bool(payload.get("dry_run", True))
top_k = int(payload.get("top_k", 10))
save_dir = str(payload.get("save_dir") or "")
llm_model = str(payload.get("llm_model") or "gemini-4-hydrogen")
embed_model = str(payload.get("embed_model") or "facebook/contriever")
cap_usd = payload.get("cap_usd")
cap_usd = float(cap_usd) if cap_usd is not None else None
spent_usd = float(payload.get("spent_usd", 0.0) or 0.0)
node_scopes = dict(payload.get("node_scopes") or {})
for n in nodes:
    node_scopes.setdefault(str(n["id"]), str(n.get("scope", "default")))

_INPUT_USD_PER_1M = 2.50
_OUTPUT_USD_PER_1M = 10.00


def _compute_cost_usd(p_tok: int, c_tok: int) -> float:
    return (max(0, p_tok) / 1_000_000.0) * _INPUT_USD_PER_1M + (
        max(0, c_tok) / 1_000_000.0
    ) * _OUTPUT_USD_PER_1M


def _read_llm_cache_tokens(cache_dir: Path) -> tuple[int, int]:
    import sqlite3

    p_total = 0
    c_total = 0
    if not cache_dir.is_dir():
        return 0, 0
    for db_p in cache_dir.glob("*.sqlite"):
        try:
            conn = sqlite3.connect(str(db_p))
            for row in conn.execute("SELECT metadata FROM cache"):
                meta = json.loads(row[0]) if row and row[0] else {}
                if isinstance(meta, dict):
                    p_total += int(meta.get("prompt_tokens", 0) or 0)
                    c_total += int(meta.get("completion_tokens", 0) or 0)
            conn.close()
        except Exception:
            pass
    return p_total, c_total


class _BudgetExceeded(RuntimeError):
    pass


query_latencies_ms = {}
usage = {"prompt_tokens": 0, "completion_tokens": 0}
results = []
ingest_s = 0.0
blocked = False
blocked_reason = None

if not dry_run:
    import contextlib
    from hipporag import HippoRAG

    api_key = os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY") or ""
    if api_key and not os.environ.get("OPENAI_API_KEY"):
        os.environ["OPENAI_API_KEY"] = api_key
    Path(save_dir).mkdir(parents=True, exist_ok=True)
    pre_cache_p, pre_cache_c = _read_llm_cache_tokens(Path(save_dir) / "llm_cache")
    with contextlib.redirect_stdout(sys.stderr):
        hippo = HippoRAG(
            save_dir=save_dir,
            llm_model_name=llm_model,
            llm_base_url="https://generativelanguage.googleapis.com/v1beta/openai/",
            embedding_model_name=embed_model,
        )
    llm_obj = getattr(hippo, "llm_model", None)
    llm_cfg = getattr(llm_obj, "llm_config", None)
    if llm_cfg is not None and isinstance(getattr(llm_cfg, "generate_params", None), dict):
        llm_cfg.generate_params.pop("seed", None)
    openai_cli = getattr(llm_obj, "openai_client", None)
    if openai_cli is not None and getattr(getattr(openai_cli, "chat", None), "completions", None) is not None:
        _orig_create = openai_cli.chat.completions.create
        def _wrapped_create(*args, **kwargs):
            if cap_usd is not None and spent_usd + _compute_cost_usd(
                usage["prompt_tokens"], usage["completion_tokens"]
            ) > cap_usd:
                raise _BudgetExceeded("budget_exceeded")
            kwargs.pop("seed", None)
            resp = _orig_create(*args, **kwargs)
            resp_usage = getattr(resp, "usage", None)
            if resp_usage is not None:
                usage["prompt_tokens"] += int(getattr(resp_usage, "prompt_tokens", 0) or 0)
                usage["completion_tokens"] += int(getattr(resp_usage, "completion_tokens", 0) or 0)
            if cap_usd is not None and spent_usd + _compute_cost_usd(
                usage["prompt_tokens"], usage["completion_tokens"]
            ) > cap_usd:
                raise _BudgetExceeded("budget_exceeded")
            return resp
        openai_cli.chat.completions.create = _wrapped_create
    docs = [str(n.get("body") or n["id"]) for n in nodes]
    body_to_ids = {}
    for n in nodes:
        body_to_ids.setdefault(str(n.get("body") or n["id"]), []).append(str(n["id"]))

    t_ing = time.perf_counter()
    try:
        if docs:
            with contextlib.redirect_stdout(sys.stderr):
                hippo.index(docs=docs)
        ingest_s = time.perf_counter() - t_ing

        for q in queries:
            if cap_usd is not None and spent_usd + _compute_cost_usd(
                usage["prompt_tokens"], usage["completion_tokens"]
            ) > cap_usd:
                raise _BudgetExceeded("budget_exceeded")
            t_q = time.perf_counter()
            with contextlib.redirect_stdout(sys.stderr):
                ret = hippo.retrieve(queries=[q["text"]], num_to_retrieve=top_k)
            query_latencies_ms[q["id"]] = (time.perf_counter() - t_q) * 1000.0
            q_res = ret[0] if isinstance(ret, list) and ret else None
            passages = list(getattr(q_res, "docs", []) or [])
            q_scope = q.get("scope")
            r_ids = []
            for p in passages:
                for nid in body_to_ids.get(str(p), []):
                    if q_scope is not None and node_scopes.get(nid, "default") != str(q_scope):
                        continue
                    if nid not in r_ids:
                        r_ids.append(nid)
            results.append({"id": q["id"], "retrieved_ids": r_ids[:top_k]})
    except _BudgetExceeded as exc:
        ingest_s = time.perf_counter() - t_ing
        blocked = True
        blocked_reason = str(exc)

    live_p = int(usage["prompt_tokens"])
    live_c = int(usage["completion_tokens"])
    if live_p == 0 and live_c == 0:
        live_p = int(getattr(llm_obj, "prompt_tokens", 0) or 0)
        live_c = int(getattr(llm_obj, "completion_tokens", 0) or 0)
    post_cache_p, post_cache_c = _read_llm_cache_tokens(Path(save_dir) / "llm_cache")
    usage["prompt_tokens"] = max(post_cache_p, pre_cache_p + live_p)
    usage["completion_tokens"] = max(post_cache_c, pre_cache_c + live_c)
else:
    t_ing = time.perf_counter()
    adj = {}
    for e in edges:
        adj.setdefault(str(e["from"]), []).append(e)
    node_map = {str(n["id"]): n for n in nodes}
    ingest_s = time.perf_counter() - t_ing

    for q in queries:
        t_q = time.perf_counter()
        hops = max(1, min(3, int(q.get("hops", 1))))
        as_of = q.get("as_of")
        q_scope = q.get("scope")
        seeds = list(q.get("seed_ids") or [])
        if not seeds:
            tokens = [t.lower() for t in str(q.get("text", "")).split() if t.strip()]
            seeds = [
                str(n["id"])
                for n in nodes
                if (q_scope is None or str(n.get("scope", "default")) == str(q_scope))
                and any(t in str(n.get("body", "")).lower() for t in tokens)
            ][:3]
        visited = []
        seen = set()
        frontier = [(s, 0) for s in seeds]
        while frontier:
            curr, depth = frontier.pop(0)
            if curr in seen:
                continue
            n = node_map.get(curr, {})
            if q_scope is not None and str(n.get("scope", "default")) != str(q_scope):
                continue
            if as_of is not None:
                vf, vu = n.get("valid_from"), n.get("valid_until")
                if (vf is not None and vf > as_of) or (vu is not None and vu <= as_of):
                    continue
            seen.add(curr)
            visited.append(curr)
            if depth < hops:
                for e in adj.get(curr, []):
                    if as_of is not None:
                        evf, evu = e.get("valid_from"), e.get("valid_until")
                        if (evf is not None and evf > as_of) or (evu is not None and evu <= as_of):
                            continue
                    frontier.append((str(e["to"]), depth + 1))
        query_latencies_ms[q["id"]] = (time.perf_counter() - t_q) * 1000.0
        results.append({"id": q["id"], "retrieved_ids": visited})

print(
    json.dumps(
        {
            "version": version,
            "dry_run": dry_run,
            "blocked": blocked,
            "blocked_reason": blocked_reason,
            "ingest_s": ingest_s,
            "query_latencies_ms": query_latencies_ms,
            "usage": usage,
            "results": results,
        }
    )
)
"""


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _percentile(sorted_values: list[float], fraction: float) -> float:
    if not sorted_values:
        return 0.0
    idx = max(0, min(len(sorted_values) - 1, int(len(sorted_values) * fraction + 0.999999) - 1))
    return float(sorted_values[idx])


def resolve_hipporag_python() -> Path:
    """Resolve the isolated HippoRAG2 Python interpreter without reading safe settings."""
    override = os.environ.get("FATHOMDB_HIPPORAG_PYTHON")
    return Path(override) if override else DEFAULT_HIPPORAG_PYTHON


def validate_safe_hipporag_settings(settings: dict[str, Any]) -> None:
    """Reject host-path keys or absolute filesystem paths in safe ``settings``."""
    for key, value in settings.items():
        if key in _FORBIDDEN_SETTINGS_KEYS:
            raise ValueError(f"forbidden host-path setting key: {key}")
        if isinstance(value, str) and (value.startswith("/") or ":\\" in value):
            raise ValueError(f"safe settings must not contain host paths: {key}")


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
        "source": {"url": None, "locator": str(summary_path), "sha256": _sha(summary_path)},
        "comparability": "context_only",
        "reason": reason,
    }


def _build_metrics(
    scoreboard: str,
    *,
    per_item: list[dict[str, Any]],
    timings_ms: list[float],
    ingest_s: float,
    num_items: int,
    storage_mib: float = 0.0,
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
    """Run Track 3 benchmark via isolated HippoRAG2 venv subprocess bridge."""
    settings = definition.get("settings", {})
    validate_safe_hipporag_settings(settings)

    hipporag_python = resolve_hipporag_python()
    if not hipporag_python.is_file():
        raise FileNotFoundError(f"HippoRAG2 python binary not found at {hipporag_python}")

    ctx = context if context is not None else json.loads(os.environ.get("FATHOMDB_ADAPTER_CONTEXT", "{}"))
    budget = ctx.get("budget") or {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True}
    checkpoint_root = ctx.get("checkpoint_root") or (artifact_root / "checkpoints")
    client = ReaderJudgeClient(budget)
    store = CheckpointStore(
        checkpoint_root,
        identity=build_checkpoint_identity(
            adapter="hipporag2_track3",
            definition=definition,
            inputs=inputs,
            model=client.model,
            dry_run=client.dry_run,
        ),
    )
    client.attach_checkpoint_store(store)

    nodes, edges, queries, gold = _load_graph_inputs(inputs)
    pending_queries = [q for q in queries if not store.is_done(q["id"])]
    top_k = int(definition["workload"].get("top_k", 10))
    hipporag_dry_run = (
        bool(settings["hipporag_dry_run"])
        if "hipporag_dry_run" in settings and settings["hipporag_dry_run"] is not None
        else client.dry_run
    )
    index_dir = (
        Path(ctx["checkpoint_root"]) / "hipporag_index"
        if ctx.get("checkpoint_root")
        else (artifact_root / "hipporag_index")
    )
    summary_path = artifact_root / "summary.json"
    summary_path.parent.mkdir(parents=True, exist_ok=True)
    node_scopes = {str(n["id"]): str(n.get("scope", "default")) for n in nodes}

    t0 = time.perf_counter()
    worker_out: dict[str, Any] = {"version": "2.0.0", "results": [], "ingest_s": 0.0, "query_latencies_ms": {}, "usage": {}}
    if pending_queries:
        proc = subprocess.run(
            [str(hipporag_python), "-c", _BRIDGE_SCRIPT],
            input=json.dumps(
                {
                    "nodes": nodes,
                    "edges": edges,
                    "queries": pending_queries,
                    "dry_run": hipporag_dry_run,
                    "top_k": top_k,
                    "save_dir": str(index_dir),
                    "llm_model": client._api_model_name(),
                    "embed_model": str(settings.get("embed_model", "facebook/contriever")),
                    "cap_usd": client.cap_usd,
                    "spent_usd": float(store.totals().get("cost_usd", 0.0)),
                    "node_scopes": node_scopes,
                },
                allow_nan=False,
            ),
            text=True,
            capture_output=True,
            check=False,
            env={k: v for k, v in os.environ.items() if k != "PYTHONPATH"},
        )
        if proc.returncode != 0:
            raise RuntimeError(f"HippoRAG2 bridge failed: {proc.stderr.strip()}")
        stdout_lines = [ln.strip() for ln in proc.stdout.splitlines() if ln.strip()]
        worker_out = json.loads(stdout_lines[-1] if stdout_lines else proc.stdout)
    bridge_elapsed_s = time.perf_counter() - t0
    ingest_s = float(worker_out.get("ingest_s", bridge_elapsed_s))
    query_latencies_ms = worker_out.get("query_latencies_ms") or {}
    worker_usage = worker_out.get("usage") or {}
    internal_p_tok = int(worker_usage.get("prompt_tokens", 0) or 0)
    internal_c_tok = int(worker_usage.get("completion_tokens", 0) or 0)
    internal_cost_usd = _common._compute_cost_usd(internal_p_tok, internal_c_tok)
    storage_mib = (
        sum(p.stat().st_size for p in index_dir.rglob("*") if p.is_file()) / (1024.0 * 1024.0)
        if index_dir.exists()
        else 0.0
    )

    if bool(worker_out.get("blocked")) or (
        float(store.totals().get("cost_usd", 0.0)) + internal_cost_usd > client.cap_usd
    ):
        blocked_reason = str(worker_out.get("blocked_reason") or "budget_exceeded")
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track3-detail.v1",
                    "product": "HippoRAG2",
                    "blocked": True,
                    "reason": blocked_reason,
                    "ingest_s": ingest_s,
                    "storage_mib": storage_mib,
                    "cost_usd": float(store.totals().get("cost_usd", 0.0)) + internal_cost_usd,
                    "totals": store.totals(),
                },
                indent=2,
                allow_nan=False,
            )
            + "\n",
            encoding="utf-8",
        )
        return _blocked_result(definition, summary_path, reason=blocked_reason)

    retrieved_by_qid = {
        str(item["id"]): list(item.get("retrieved_ids", []))
        for item in worker_out.get("results", [])
    }
    node_by_id = {str(n["id"]): n for n in nodes}

    timings_ms: list[float] = []
    per_item: list[dict[str, Any]] = []
    per_query_bridge_ms = (bridge_elapsed_s * 1000.0) / max(1, len(pending_queries))

    for q in queries:
        qid = q["id"]
        if store.is_done(qid):
            cached = store.get(qid)
            if cached is not None:
                payload = cached["payload"]
                per_item.append(payload)
                timings_ms.append(float(payload.get("latency_ms", 0.0)))
            continue

        q_bridge_ms = float(query_latencies_ms.get(qid, per_query_bridge_ms))
        retrieved_ids = retrieved_by_qid.get(qid, [])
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
            except _common.BudgetExceededError as exc:
                summary_path.write_text(
                    json.dumps(
                        {
                            "schema_version": "competitive.track3-detail.v1",
                            "product": "HippoRAG2",
                            "blocked": True,
                            "reason": str(exc),
                            "ingest_s": ingest_s,
                            "storage_mib": storage_mib,
                            "cost_usd": float(store.totals().get("cost_usd", 0.0)) + internal_cost_usd,
                            "totals": store.totals(),
                        },
                        indent=2,
                        allow_nan=False,
                    )
                    + "\n",
                    encoding="utf-8",
                )
                return _blocked_result(definition, summary_path)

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
            total_ms = q_bridge_ms + answer_ms + judge_ms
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
            total_ms = q_bridge_ms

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

    totals = store.totals()
    totals["cost_usd"] = float(totals["cost_usd"]) + internal_cost_usd
    totals["prompt_tokens"] = int(totals["prompt_tokens"]) + internal_p_tok
    totals["completion_tokens"] = int(totals["completion_tokens"]) + internal_c_tok
    totals["total_tokens"] = int(totals["prompt_tokens"]) + int(totals["completion_tokens"])

    metrics = _build_metrics(
        definition["scoreboard"],
        per_item=per_item,
        timings_ms=timings_ms,
        ingest_s=ingest_s,
        num_items=len(nodes) + len(edges),
        storage_mib=storage_mib,
        totals=totals,
        context=ctx,
    )

    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track3-detail.v1",
                "product": "HippoRAG2",
                "hipporag_version": str(worker_out.get("version") or "2.0.0"),
                "queries_completed": len(per_item),
                "ingest_s": ingest_s,
                "latency_ms": _percentile(sorted(timings_ms), 0.50),
                "storage_mib": storage_mib,
                "cost_usd": float(totals["cost_usd"]),
                "internal_usage": {
                    "prompt_tokens": internal_p_tok,
                    "completion_tokens": internal_c_tok,
                    "cost_usd": internal_cost_usd,
                },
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
        "status": "complete",
        "observed": {
            "product_version": (
                definition["product"]["version"]
                if isinstance(definition.get("product"), dict)
                and definition["product"].get("version")
                else str(worker_out.get("version") or "2.0.0")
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
