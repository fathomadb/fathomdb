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
import math
import os
import sys
import time
import uuid
from pathlib import Path

try:
    import fcntl as _FCNTL
except ImportError:
    _FCNTL = None

try:
    import msvcrt as _MSVCRT
except ImportError:
    _MSVCRT = None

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
client_dry_run = bool(payload.get("client_dry_run", dry_run))
if client_dry_run and not dry_run:
    raise ValueError("dry_run_budget_violation: client_dry_run=True forbids live HippoRAG2 execution")

top_k = int(payload.get("top_k", 10))
save_dir = str(payload.get("save_dir") or "")
llm_model = str(payload.get("llm_model") or "gemini-4-hydrogen")
embed_model = str(payload.get("embed_model") or "facebook/contriever")
cap_usd = payload.get("cap_usd")
cap_usd = float(cap_usd) if cap_usd is not None else None
spent_usd = float(payload.get("spent_usd", 0.0) or 0.0)
max_output_tokens = int(payload.get("max_output_tokens", 1024) or 1024)
spend_ledger_path = Path(payload["spend_ledger_path"]) if payload.get("spend_ledger_path") else None
spend_lock_path = Path(payload["spend_lock_path"]) if payload.get("spend_lock_path") else (
    spend_ledger_path.with_suffix(".lock") if spend_ledger_path is not None else None
)
node_scopes = dict(payload.get("node_scopes") or {})
for n in nodes:
    node_scopes.setdefault(str(n["id"]), str(n.get("scope", "default")))

LOCAL_EMBED_MODEL_ALLOWLIST = frozenset({
    "facebook/contriever",
    "BAAI/bge-small-en-v1.5",
    "BAAI/bge-base-en-v1.5",
})

_INPUT_USD_PER_1M = 2.50
_OUTPUT_USD_PER_1M = 10.00
_LLM_PRICING = {
    "gemini-hydrogen": (_INPUT_USD_PER_1M, _OUTPUT_USD_PER_1M),
    "gemini-4-hydrogen": (_INPUT_USD_PER_1M, _OUTPUT_USD_PER_1M),
    "models/gemini-4-hydrogen": (_INPUT_USD_PER_1M, _OUTPUT_USD_PER_1M),
}


@contextlib.contextmanager
def _lock_ledger(lock_path):
    if lock_path is None:
        yield
        return
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with lock_path.open("a+b") as handle:
        fd = handle.fileno()
        if _FCNTL is not None:
            _FCNTL.flock(fd, _FCNTL.LOCK_EX)
            try:
                yield
            finally:
                _FCNTL.flock(fd, _FCNTL.LOCK_UN)
        elif _MSVCRT is not None:
            handle.seek(0, os.SEEK_END)
            if handle.tell() == 0:
                handle.write(b"\0")
                handle.flush()
            handle.seek(0)
            _MSVCRT.locking(fd, _MSVCRT.LK_LOCK, 1)
            try:
                yield
            finally:
                handle.seek(0)
                _MSVCRT.locking(fd, _MSVCRT.LK_UNLCK, 1)
        else:
            raise RuntimeError("unsupported OS for spend ledger locking")


def _compute_cost_usd(p_tok: int, c_tok: int, model: str = llm_model) -> float:
    rates = _LLM_PRICING.get(str(model or "").strip())
    if rates is None:
        raise _UnboundedSpend("unbounded_provider_spend")
    return (max(0, p_tok) / 1_000_000.0) * rates[0] + (max(0, c_tok) / 1_000_000.0) * rates[1]


def _estimate_prompt_upper_bound(args, kwargs) -> int:
    payload_val = kwargs.get("messages") or kwargs.get("contents") or kwargs.get("prompt")
    if payload_val is None:
        payload_val = args if args else kwargs
    if isinstance(payload_val, (list, tuple)):
        total_b = sum(len(json.dumps(x, sort_keys=True, default=str, ensure_ascii=False).encode("utf-8")) for x in payload_val)
        return max(1, total_b + 256 + 128 * len(payload_val))
    raw_s = payload_val if isinstance(payload_val, str) else json.dumps(payload_val, sort_keys=True, default=str, ensure_ascii=False)
    return max(1, len(raw_s.encode("utf-8")) + 256)


_STATE_PREC = {"reserved": 1, "aborted_not_sent": 2, "reconciled": 3}


def _reduce_ledger_cost(ledger_path):
    if ledger_path is None or not ledger_path.is_file():
        return None
    by_op = {}
    legacy = []
    for line_no, raw_line in enumerate(ledger_path.read_text(encoding="utf-8").splitlines(), start=1):
        line = raw_line.strip()
        if not line:
            continue
        try:
            entry = json.loads(line)
        except json.JSONDecodeError as exc:
            raise _UnboundedSpend(f"corrupt_spend_ledger: torn JSON on line {line_no}") from exc
        if not isinstance(entry, dict):
            raise _UnboundedSpend(f"corrupt_spend_ledger: non-object JSON on line {line_no}")
        for f_name in ("cost_usd", "reserved_usd"):
            if f_name in entry and entry[f_name] is not None:
                raw_v = entry[f_name]
                if isinstance(raw_v, bool) or not isinstance(raw_v, (int, float)):
                    raise _UnboundedSpend(f"corrupt_spend_ledger: non-numeric {f_name}")
                fv = float(raw_v)
                if not math.isfinite(fv) or fv < 0.0:
                    raise _UnboundedSpend(f"corrupt_spend_ledger: invalid {f_name}")
        oid = entry.get("op_id")
        if isinstance(oid, str) and oid:
            raw_cell = entry.get("cell_id")
            ckey = str(raw_cell) if isinstance(raw_cell, str) and raw_cell else None
            key = (ckey, oid)
            prev = by_op.get(key)
            if prev is None:
                by_op[key] = entry
            else:
                cur_s = str(prev.get("state") or "reconciled")
                new_s = str(entry.get("state") or "reconciled")
                if not (cur_s == "reconciled" and new_s != "reconciled"):
                    if _STATE_PREC.get(new_s, 3) >= _STATE_PREC.get(cur_s, 3):
                        by_op[key] = entry
        else:
            legacy.append(entry)
    total = 0.0
    for e in list(legacy) + list(by_op.values()):
        if str(e.get("state") or "reconciled") == "aborted_not_sent":
            continue
        raw_c = e.get("cost_usd")
        if raw_c is None:
            raw_c = e.get("reserved_usd", 0.0)
        total += float(raw_c or 0.0)
    return total


def _append_ledger_entry(entry):
    if spend_ledger_path is None:
        return
    spend_ledger_path.parent.mkdir(parents=True, exist_ok=True)
    with spend_ledger_path.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(entry, allow_nan=False) + "\n")
        handle.flush()
        os.fsync(handle.fileno())


def _extract_openai_usage(resp):
    u = getattr(resp, "usage", None) or getattr(resp, "usage_metadata", None)
    if u is None and isinstance(resp, dict):
        u = resp.get("usage") or resp.get("usage_metadata")
    if u is None:
        return None, None, 0

    def _g(obj, *keys):
        if obj is None:
            return None
        if isinstance(obj, dict):
            for k in keys:
                if k in obj and obj[k] is not None:
                    return obj[k]
            return None
        for k in keys:
            v = getattr(obj, k, None)
            if v is not None:
                return v
        return None

    p = _g(u, "prompt_tokens", "prompt_token_count", "input_tokens")
    c = _g(u, "completion_tokens", "candidates_token_count", "output_tokens")
    t = _g(u, "thoughts_token_count", "reasoning_tokens")
    if t is None:
        det = _g(u, "completion_tokens_details", "output_tokens_details")
        t = _g(det, "reasoning_tokens", "thoughts_token_count")
    return (max(0, int(p)) if p is not None else None), (max(0, int(c)) if c is not None else None), (max(0, int(t)) if t is not None else 0)


class _BudgetExceeded(RuntimeError):
    pass


class _UnboundedSpend(RuntimeError):
    pass


query_latencies_ms = {}
usage = {"prompt_tokens": 0, "completion_tokens": 0, "thoughts_tokens": 0}
results = []
ingest_s = 0.0
blocked = False
blocked_reason = None
_cost_state = {"in_mem_cost": spent_usd}

if not dry_run:
    if embed_model not in LOCAL_EMBED_MODEL_ALLOWLIST:
        blocked = True
        blocked_reason = "unbounded_provider_spend"
    elif str(llm_model or "").strip() not in _LLM_PRICING:
        blocked = True
        blocked_reason = "unbounded_provider_spend"
    else:
        from hipporag import HippoRAG

        api_key = os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY") or ""
        if api_key and not os.environ.get("OPENAI_API_KEY"):
            os.environ["OPENAI_API_KEY"] = api_key
        Path(save_dir).mkdir(parents=True, exist_ok=True)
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
            llm_cfg.generate_params.setdefault("max_tokens", max_output_tokens)
        openai_cli = getattr(llm_obj, "openai_client", None)
        completions_obj = getattr(getattr(openai_cli, "chat", None), "completions", None)
        _orig_create = getattr(completions_obj, "create", None)
        if not callable(_orig_create):
            blocked = True
            blocked_reason = "unbounded_provider_spend"
        else:
            def _wrapped_create(*args, **kwargs):
                kwargs.pop("seed", None)
                n_val = kwargs.get("n")
                if n_val is not None and (isinstance(n_val, bool) or not isinstance(n_val, int) or n_val != 1):
                    raise _UnboundedSpend("unbounded_provider_spend")
                has_mt = "max_tokens" in kwargs and kwargs["max_tokens"] is not None
                has_mct = "max_completion_tokens" in kwargs and kwargs["max_completion_tokens"] is not None
                call_max_out = max_output_tokens
                if has_mt:
                    raw_mt = kwargs["max_tokens"]
                    if isinstance(raw_mt, bool) or not isinstance(raw_mt, int) or raw_mt < 1:
                        raise _UnboundedSpend("unbounded_provider_spend")
                    call_max_out = min(call_max_out, raw_mt)
                if has_mct:
                    raw_mct = kwargs["max_completion_tokens"]
                    if isinstance(raw_mct, bool) or not isinstance(raw_mct, int) or raw_mct < 1:
                        raise _UnboundedSpend("unbounded_provider_spend")
                    call_max_out = min(call_max_out, raw_mct)
                if has_mt:
                    kwargs["max_tokens"] = call_max_out
                if has_mct:
                    kwargs["max_completion_tokens"] = call_max_out
                if not has_mt and not has_mct:
                    kwargs["max_tokens"] = call_max_out
                call_model = str(kwargs.get("model") or llm_model)
                max_prompt_tok = _estimate_prompt_upper_bound(args, kwargs)
                reserved_usd = _compute_cost_usd(max_prompt_tok, call_max_out, call_model)
                op_id = uuid.uuid4().hex
                with _lock_ledger(spend_lock_path):
                    ledger_cost = _reduce_ledger_cost(spend_ledger_path)
                    active_cost = max(ledger_cost, spent_usd) if ledger_cost is not None else _cost_state["in_mem_cost"]
                    if cap_usd is not None and active_cost + reserved_usd > cap_usd:
                        raise _BudgetExceeded("budget_exceeded")
                    _append_ledger_entry({
                        "op_id": op_id,
                        "state": "reserved",
                        "stage": "hipporag2_llm",
                        "item_id": None,
                        "reserved_usd": reserved_usd,
                        "cost_usd": reserved_usd,
                        "max_prompt_tokens": max_prompt_tok,
                        "max_output_tokens": call_max_out,
                        "prompt_tokens": max_prompt_tok,
                        "completion_tokens": call_max_out,
                        "thoughts_tokens": 0,
                        "total_tokens": max_prompt_tok + call_max_out,
                        "model": call_model,
                    })
                resp = _orig_create(*args, **kwargs)
                p_val, c_val, t_val = _extract_openai_usage(resp)
                final_p = p_val if p_val is not None else max_prompt_tok
                final_c_raw = c_val if c_val is not None else call_max_out
                billed_c = final_c_raw + t_val
                actual_usd = _compute_cost_usd(final_p, billed_c, call_model)
                usage["prompt_tokens"] += final_p
                usage["completion_tokens"] += billed_c
                usage["thoughts_tokens"] += t_val
                with _lock_ledger(spend_lock_path):
                    _append_ledger_entry({
                        "op_id": op_id,
                        "state": "reconciled",
                        "stage": "hipporag2_llm",
                        "item_id": None,
                        "cost_usd": actual_usd,
                        "prompt_tokens": final_p,
                        "completion_tokens": billed_c,
                        "thoughts_tokens": t_val,
                        "total_tokens": final_p + billed_c,
                        "model": call_model,
                    })
                    _cost_state["in_mem_cost"] += actual_usd
                    ledger_cost_after = _reduce_ledger_cost(spend_ledger_path)
                    active_after = max(ledger_cost_after, spent_usd) if ledger_cost_after is not None else _cost_state["in_mem_cost"]
                    if cap_usd is not None and active_after > cap_usd:
                        raise _BudgetExceeded("budget_exceeded")
                return resp

            completions_obj.create = _wrapped_create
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
                    with _lock_ledger(spend_lock_path):
                        ledger_cost = _reduce_ledger_cost(spend_ledger_path)
                        active_cost = max(ledger_cost, spent_usd) if ledger_cost is not None else _cost_state["in_mem_cost"]
                    if cap_usd is not None and active_cost > cap_usd:
                        raise _BudgetExceeded("budget_exceeded")
                    t_q = time.perf_counter()
                    with contextlib.redirect_stdout(sys.stderr):
                        ret = hippo.retrieve(queries=[q["text"]], num_to_retrieve=top_k)
                    query_latencies_ms[q["id"]] = (time.perf_counter() - t_q) * 1000.0
                    q_res = ret[0] if isinstance(ret, list) and ret else None
                    passages = list(getattr(q_res, "docs", []) or [])
                    q_scope = q.get("scope")
                    r_ids = []
                    raw_ids = []
                    dropped_foreign = 0
                    unmappable_count = 0
                    ambiguous_body_matches = 0
                    for p in passages:
                        matched = body_to_ids.get(str(p), [])
                        if not matched:
                            unmappable_count += 1
                            continue
                        if len(matched) > 1:
                            distinct_scopes = {node_scopes.get(nid, "default") for nid in matched}
                            if len(distinct_scopes) > 1:
                                ambiguous_body_matches += 1
                        for nid in matched:
                            raw_ids.append(nid)
                            if q_scope is not None and node_scopes.get(nid, "default") != str(q_scope):
                                dropped_foreign += 1
                                continue
                            if nid not in r_ids:
                                r_ids.append(nid)
                    results.append({
                        "id": q["id"],
                        "retrieved_ids": r_ids[:top_k],
                        "raw_candidate_ids": raw_ids,
                        "post_filter_dropped_foreign_count": dropped_foreign,
                        "unmappable_passage_count": unmappable_count,
                        "ambiguous_body_matches": ambiguous_body_matches,
                        "scope_observation_mode": "adapter_post_filtered",
                    })
            except _BudgetExceeded as exc:
                ingest_s = time.perf_counter() - t_ing
                blocked = True
                blocked_reason = str(exc) or "budget_exceeded"
            except _UnboundedSpend as exc:
                ingest_s = time.perf_counter() - t_ing
                blocked = True
                blocked_reason = str(exc) or "unbounded_provider_spend"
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
        raw_ids = []
        dropped_foreign = 0
        seen = set()
        frontier = [(s, 0) for s in seeds]
        while frontier:
            curr, depth = frontier.pop(0)
            if curr in seen:
                continue
            raw_ids.append(str(curr))
            n = node_map.get(curr, {})
            if q_scope is not None and str(n.get("scope", "default")) != str(q_scope):
                dropped_foreign += 1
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
        results.append({
            "id": q["id"],
            "retrieved_ids": visited,
            "raw_candidate_ids": raw_ids,
            "post_filter_dropped_foreign_count": dropped_foreign,
            "unmappable_passage_count": 0,
            "ambiguous_body_matches": 0,
            "scope_observation_mode": "adapter_post_filtered",
        })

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
    if client.dry_run and not hipporag_dry_run:
        raise ValueError(
            "dry_run_budget_violation: client.dry_run=True is incompatible with hipporag_dry_run=False"
        )
    bridge_timeout_s = max(1, int(settings.get("bridge_timeout_s", 1800)))
    index_dir = (
        Path(ctx["checkpoint_root"]) / "hipporag_index"
        if ctx.get("checkpoint_root")
        else (artifact_root / "hipporag_index")
    )
    summary_path = artifact_root / "summary.json"
    summary_path.parent.mkdir(parents=True, exist_ok=True)
    node_scopes = {str(n["id"]): str(n.get("scope", "default")) for n in nodes}

    def _write_blocked_summary(
        reason: str,
        *,
        detail: str | None = None,
        ingest_elapsed: float = 0.0,
        storage_mb: float = 0.0,
    ) -> dict[str, Any]:
        store.reload_spend_ledger()
        client.authority.sync_from_store()
        totals_now = store.totals()
        internal_now = store.spend_totals(stages={"hipporag2_llm", "hipporag2_embed"})
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track3-detail.v1",
                    "product": "HippoRAG2",
                    "blocked": True,
                    "reason": reason,
                    "detail": detail or reason,
                    "ingest_s": ingest_elapsed,
                    "storage_mib": storage_mb,
                    "cost_usd": float(totals_now.get("cost_usd", 0.0)),
                    "internal_usage": internal_now,
                    "totals": totals_now,
                },
                indent=2,
                allow_nan=False,
            )
            + "\n",
            encoding="utf-8",
        )
        return _blocked_result(definition, summary_path, reason=reason)

    t0 = time.perf_counter()
    worker_out: dict[str, Any] = {"version": "2.0.0", "results": [], "ingest_s": 0.0, "query_latencies_ms": {}, "usage": {}}
    if pending_queries:
        try:
            proc = subprocess.run(
                [str(hipporag_python), "-c", _BRIDGE_SCRIPT],
                input=json.dumps(
                    {
                        "nodes": nodes,
                        "edges": edges,
                        "queries": pending_queries,
                        "dry_run": hipporag_dry_run,
                        "client_dry_run": client.dry_run,
                        "top_k": top_k,
                        "save_dir": str(index_dir),
                        "llm_model": client._api_model_name(),
                        "embed_model": str(settings.get("embed_model", "facebook/contriever")),
                        "cap_usd": client.cap_usd,
                        "spent_usd": float(store.totals().get("cost_usd", 0.0)),
                        "max_output_tokens": client.authority.internal_max_output_tokens,
                        "spend_ledger_path": str(store.spend_ledger_path),
                        "spend_lock_path": str(store.spend_lock_path),
                        "node_scopes": node_scopes,
                    },
                    allow_nan=False,
                ),
                text=True,
                capture_output=True,
                check=False,
                timeout=bridge_timeout_s,
                env={k: v for k, v in os.environ.items() if k != "PYTHONPATH"},
            )
        except subprocess.TimeoutExpired as exc:
            elapsed = time.perf_counter() - t0
            storage_now = (
                sum(p.stat().st_size for p in index_dir.rglob("*") if p.is_file()) / (1024.0 * 1024.0)
                if index_dir.exists()
                else 0.0
            )
            return _write_blocked_summary(
                "bridge_timed_out",
                detail=str(exc),
                ingest_elapsed=elapsed,
                storage_mb=storage_now,
            )
        finally:
            store.reload_spend_ledger()
            client.authority.sync_from_store()
        if proc.returncode != 0:
            raise RuntimeError(f"HippoRAG2 bridge failed: {proc.stderr.strip()}")
        stdout_lines = [ln.strip() for ln in proc.stdout.splitlines() if ln.strip()]
        worker_out = json.loads(stdout_lines[-1] if stdout_lines else proc.stdout)
    bridge_elapsed_s = time.perf_counter() - t0
    ingest_s = float(worker_out.get("ingest_s", bridge_elapsed_s))
    query_latencies_ms = worker_out.get("query_latencies_ms") or {}
    storage_mib = (
        sum(p.stat().st_size for p in index_dir.rglob("*") if p.is_file()) / (1024.0 * 1024.0)
        if index_dir.exists()
        else 0.0
    )

    store.reload_spend_ledger()
    client.authority.sync_from_store()
    if bool(worker_out.get("blocked")) or (
        float(store.totals().get("cost_usd", 0.0)) > client.cap_usd
    ):
        blocked_reason = str(worker_out.get("blocked_reason") or "budget_exceeded")
        return _write_blocked_summary(
            blocked_reason,
            ingest_elapsed=ingest_s,
            storage_mb=storage_mib,
        )

    worker_items_by_qid = {
        str(item["id"]): dict(item)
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
        w_item = worker_items_by_qid.get(qid, {})
        retrieved_ids = list(w_item.get("retrieved_ids", []))
        gold_entry = gold.get(qid, {})
        if isinstance(gold_entry, str):
            gold_entry = {"answer": gold_entry}
        expected_ids = list(gold_entry.get("evidence_ids") or [])
        gold_path = list(gold_entry.get("path") or expected_ids)
        raw_cands_raw = w_item.get("raw_candidate_ids")
        dropped_raw = w_item.get("post_filter_dropped_foreign_count")
        unmappable_raw = w_item.get("unmappable_passage_count")
        ambiguous_raw = w_item.get("ambiguous_body_matches")
        if (
            isinstance(raw_cands_raw, list)
            and _common._is_valid_nonneg_int(dropped_raw)
            and _common._is_valid_nonneg_int(unmappable_raw)
            and _common._is_valid_nonneg_int(ambiguous_raw)
        ):
            raw_candidate_ids: list[str] | None = [str(x) for x in raw_cands_raw]
            scope_obs = _common.summarize_scope_observation(
                mode=str(w_item.get("scope_observation_mode") or "adapter_post_filtered"),
                raw_candidate_ids=raw_candidate_ids,
                final_candidate_ids=retrieved_ids,
                node_by_id=node_by_id,
                allowed_scope=q.get("scope"),
                post_filter_dropped_foreign_count=dropped_raw,
                unmappable_passage_count=unmappable_raw,
                ambiguous_body_matches=ambiguous_raw,
            )
        else:
            raw_candidate_ids = None
            scope_obs = _common.summarize_scope_observation(
                mode="unavailable",
                raw_candidate_ids=None,
                final_candidate_ids=retrieved_ids,
                node_by_id=node_by_id,
                allowed_scope=q.get("scope"),
            )
        raw_scope_violations = scope_obs["raw_scope_violations"]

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
            except (_common.BudgetExceededError, _common.UnboundedSpendingError) as exc:
                return _write_blocked_summary(
                    _common.blocked_reason_for_spend_error(exc),
                    detail=str(exc),
                    ingest_elapsed=ingest_s,
                    storage_mb=storage_mib,
                )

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
            judge_meta = {}
            cost_usd = 0.0
            prompt_tokens = 0
            completion_tokens = 0
            total_ms = q_bridge_ms

        timings_ms.append(total_ms)
        payload = {
            "query_id": qid,
            "scope": str(q.get("scope")) if q.get("scope") is not None else None,
            "expected_ids": [str(x) for x in expected_ids],
            "gold_path": [str(x) for x in gold_path],
            "latency_ms": total_ms,
            "answer_ms": answer_ms,
            "judge_ms": judge_ms,
            "raw_candidate_ids": raw_candidate_ids if raw_candidate_ids is not None else [],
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
            "exact_citation": exact_citation_accuracy(cited_ids, expected_ids),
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

    store.reload_spend_ledger()
    totals = store.totals()
    internal_usage = store.spend_totals(stages={"hipporag2_llm", "hipporag2_embed"})
    if float(totals.get("cost_usd", 0.0)) > client.cap_usd:
        return _write_blocked_summary(
            "budget_exceeded",
            ingest_elapsed=ingest_s,
            storage_mb=storage_mib,
        )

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
    if not scope_obs_summary["scope_observation_complete"]:
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track3-detail.v1",
                    "product": "HippoRAG2",
                    "hipporag_version": str(worker_out.get("version") or "2.0.0"),
                    "blocked": True,
                    "reason": "scope_observation_unavailable",
                    "queries_completed": len(per_item),
                    "ingest_s": ingest_s,
                    "storage_mib": storage_mib,
                    "scope_observation": scope_obs_summary,
                    "cost_usd": float(totals["cost_usd"]),
                    "internal_usage": internal_usage,
                    "totals": totals,
                },
                indent=2,
                allow_nan=False,
            )
            + "\n",
            encoding="utf-8",
        )
        return _blocked_result(definition, summary_path, reason="scope_observation_unavailable")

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
        else str(worker_out.get("version") or "2.0.0")
    )

    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track3-detail.v1",
                "product": "HippoRAG2",
                "product_version": resolved_version,
                "hipporag_version": str(worker_out.get("version") or "2.0.0"),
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
                    "candidate_generation": "hipporag2_ppr_passage_retrieve_adapter_filtered",
                    "seed_selection": "dense_passage_ppr_or_dry_run_bfs",
                    "seed_scope_prefilter": False,
                    "traversal_cap": top_k,
                    "ranking_cutoff": 10,
                    "scope_observation_mode": "adapter_post_filtered",
                    "missing_scope_behavior": "defaulted_to_default_in_worker_and_counted_unknown_if_unmapped",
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
                "cost_usd": float(totals["cost_usd"]),
                "internal_usage": internal_usage,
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
