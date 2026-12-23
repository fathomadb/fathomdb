"""Track 2 Mem0 OSS adapter (competitive.adapter.v1)."""

from __future__ import annotations

import contextvars
import functools
import hashlib
import inspect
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


def _extract_usage_counts(response: Any) -> tuple[int, int]:
    if response is None:
        return 0, 0
    meta = getattr(response, "usage_metadata", None)
    if meta is None:
        meta = getattr(response, "usage", None)
    if meta is None and isinstance(response, dict):
        meta = response.get("usage_metadata") or response.get("usage")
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


def _extract_prompt_arg(args: tuple[Any, ...], kwargs: dict[str, Any]) -> Any:
    for key in ("contents", "messages", "prompt", "input", "text"):
        if key in kwargs and kwargs[key] is not None:
            return kwargs[key]
    if args:
        return args[0] if len(args) == 1 else list(args)
    return kwargs


def _wrap_mem0_authority(
    memory: Any,
    authority: _common.SharedBudgetAuthority,
    *,
    llm_model: str,
    embed_provider: str,
    embed_model: str,
    max_output_tokens: int,
    item_id_ref: list[str | None],
) -> None:
    llm = getattr(memory, "llm", None)
    if llm is None:
        raise _common.UnboundedSpendingError(
            "unbounded_provider_spend: Mem0 memory has no wrappable llm client"
        )
    wrapped_inner = False
    llm_slot_var: contextvars.ContextVar[list[dict[str, Any] | None] | None] = (
        contextvars.ContextVar(f"mem0_llm_outer_slot_{id(llm)}", default=None)
    )
    client = getattr(llm, "client", None)
    if client is not None:
        sync_models = getattr(client, "models", None)
        orig_gen = getattr(sync_models, "generate_content", None)
        if callable(orig_gen) and not getattr(orig_gen, "_fathomdb_wrapped", False):

            @functools.wraps(orig_gen)
            def _wrapped_gen(*args: Any, **kwargs: Any) -> Any:
                prompt_val = _extract_prompt_arg(args, kwargs)
                call_kwargs, eff_out = _common.clamp_genai_generate_config(
                    kwargs, max_output_tokens
                )
                call_model = str(call_kwargs.get("model") or llm_model)
                slot = llm_slot_var.get()
                if slot is not None and slot[0] is not None:
                    outer_res = slot[0]
                    slot[0] = None
                    authority.abort(outer_res, reason="delegated_to_inner")
                reservation = authority.reserve(
                    stage="mem0_llm",
                    prompt=prompt_val,
                    max_output_tokens=eff_out,
                    model=call_model,
                    item_id=item_id_ref[0],
                )
                resp = orig_gen(*args, **call_kwargs)
                authority.reconcile(reservation, response=resp)
                return resp

            _wrapped_gen._fathomdb_wrapped = True  # type: ignore[attr-defined]
            if sync_models is not None:
                sync_models.generate_content = _wrapped_gen
                wrapped_inner = True

        chat_comp = getattr(getattr(client, "chat", None), "completions", None)
        orig_create = getattr(chat_comp, "create", None)
        if callable(orig_create) and not getattr(orig_create, "_fathomdb_wrapped", False):

            @functools.wraps(orig_create)
            def _wrapped_create(*args: Any, **kwargs: Any) -> Any:
                prompt_val = _extract_prompt_arg(args, kwargs)
                call_kwargs, eff_out = _common.clamp_openai_chat_kwargs(
                    kwargs, max_output_tokens
                )
                call_model = str(call_kwargs.get("model") or llm_model)
                slot = llm_slot_var.get()
                if slot is not None and slot[0] is not None:
                    outer_res = slot[0]
                    slot[0] = None
                    authority.abort(outer_res, reason="delegated_to_inner")
                reservation = authority.reserve(
                    stage="mem0_llm",
                    prompt=prompt_val,
                    max_output_tokens=eff_out,
                    model=call_model,
                    item_id=item_id_ref[0],
                )
                resp = orig_create(*args, **call_kwargs)
                authority.reconcile(reservation, response=resp)
                return resp

            _wrapped_create._fathomdb_wrapped = True  # type: ignore[attr-defined]
            if chat_comp is not None:
                chat_comp.create = _wrapped_create
                wrapped_inner = True

    wrapped_outer = False
    orig_gen_resp = getattr(llm, "generate_response", None)
    if callable(orig_gen_resp) and not getattr(orig_gen_resp, "_fathomdb_wrapped", False):
        if inspect.iscoroutinefunction(orig_gen_resp):

            @functools.wraps(orig_gen_resp)
            async def _wrapped_async_gen_resp(*args: Any, **kwargs: Any) -> Any:
                if llm_slot_var.get() is not None:
                    return await orig_gen_resp(*args, **kwargs)
                prompt_val = _extract_prompt_arg(args, kwargs)
                reservation = authority.reserve(
                    stage="mem0_llm",
                    prompt=prompt_val,
                    max_output_tokens=max_output_tokens,
                    model=llm_model,
                    item_id=item_id_ref[0],
                )
                slot: list[dict[str, Any] | None] = [reservation]
                tok = llm_slot_var.set(slot)
                try:
                    resp = await orig_gen_resp(*args, **kwargs)
                finally:
                    llm_slot_var.reset(tok)
                if slot[0] is not None:
                    authority.reconcile(slot[0], response=resp)
                return resp

            _wrapped_async_gen_resp._fathomdb_wrapped = True  # type: ignore[attr-defined]
            llm.generate_response = _wrapped_async_gen_resp
            wrapped_outer = True
        else:

            @functools.wraps(orig_gen_resp)
            def _wrapped_sync_gen_resp(*args: Any, **kwargs: Any) -> Any:
                if llm_slot_var.get() is not None:
                    return orig_gen_resp(*args, **kwargs)
                prompt_val = _extract_prompt_arg(args, kwargs)
                reservation = authority.reserve(
                    stage="mem0_llm",
                    prompt=prompt_val,
                    max_output_tokens=max_output_tokens,
                    model=llm_model,
                    item_id=item_id_ref[0],
                )
                slot: list[dict[str, Any] | None] = [reservation]
                tok = llm_slot_var.set(slot)
                try:
                    resp = orig_gen_resp(*args, **kwargs)
                finally:
                    llm_slot_var.reset(tok)
                if slot[0] is not None:
                    authority.reconcile(slot[0], response=resp)
                return resp

            _wrapped_sync_gen_resp._fathomdb_wrapped = True  # type: ignore[attr-defined]
            llm.generate_response = _wrapped_sync_gen_resp
            wrapped_outer = True

    if not (wrapped_inner or wrapped_outer):
        raise _common.UnboundedSpendingError(
            "unbounded_provider_spend: cannot wrap Mem0 llm client"
        )

    # Meter any non-local (non-huggingface) remote embedder through SharedBudgetAuthority
    if embed_provider != "huggingface":
        _common.get_model_pricing(embed_model, kind="embed")
        embedder = getattr(memory, "embedder", None)
        if embedder is None:
            raise _common.UnboundedSpendingError(
                f"unbounded_provider_spend: remote Mem0 embedder ({embed_provider}) cannot be wrapped"
            )
        emb_wrapped_inner = False
        emb_slot_var: contextvars.ContextVar[list[dict[str, Any] | None] | None] = (
            contextvars.ContextVar(f"mem0_emb_outer_slot_{id(embedder)}", default=None)
        )
        emb_client = getattr(embedder, "client", None)
        if emb_client is not None:
            emb_models = getattr(emb_client, "models", None)
            orig_emb_content = getattr(emb_models, "embed_content", None)
            if callable(orig_emb_content) and not getattr(orig_emb_content, "_fathomdb_wrapped", False):

                @functools.wraps(orig_emb_content)
                def _wrapped_emb_content(*args: Any, **kwargs: Any) -> Any:
                    prompt_val = _extract_prompt_arg(args, kwargs)
                    call_model = str(kwargs.get("model") or embed_model)
                    slot = emb_slot_var.get()
                    if slot is not None and slot[0] is not None:
                        outer_res = slot[0]
                        slot[0] = None
                        authority.abort(outer_res, reason="delegated_to_inner")
                    reservation = authority.reserve(
                        stage="mem0_embed",
                        prompt=prompt_val,
                        max_output_tokens=0,
                        model=call_model,
                        item_id=item_id_ref[0],
                        kind="embed",
                    )
                    resp = orig_emb_content(*args, **kwargs)
                    authority.reconcile(reservation, response=resp)
                    return resp

                _wrapped_emb_content._fathomdb_wrapped = True  # type: ignore[attr-defined]
                emb_models.embed_content = _wrapped_emb_content
                emb_wrapped_inner = True

            emb_api = getattr(emb_client, "embeddings", None)
            orig_emb_create = getattr(emb_api, "create", None)
            if callable(orig_emb_create) and not getattr(orig_emb_create, "_fathomdb_wrapped", False):

                @functools.wraps(orig_emb_create)
                def _wrapped_emb_create(*args: Any, **kwargs: Any) -> Any:
                    prompt_val = _extract_prompt_arg(args, kwargs)
                    call_model = str(kwargs.get("model") or embed_model)
                    slot = emb_slot_var.get()
                    if slot is not None and slot[0] is not None:
                        outer_res = slot[0]
                        slot[0] = None
                        authority.abort(outer_res, reason="delegated_to_inner")
                    reservation = authority.reserve(
                        stage="mem0_embed",
                        prompt=prompt_val,
                        max_output_tokens=0,
                        model=call_model,
                        item_id=item_id_ref[0],
                        kind="embed",
                    )
                    resp = orig_emb_create(*args, **kwargs)
                    authority.reconcile(reservation, response=resp)
                    return resp

                _wrapped_emb_create._fathomdb_wrapped = True  # type: ignore[attr-defined]
                emb_api.create = _wrapped_emb_create
                emb_wrapped_inner = True

        emb_wrapped_outer = False
        for method_name in ("embed", "create", "embed_query", "embed_documents"):
            orig_fn = getattr(embedder, method_name, None)
            if callable(orig_fn) and not getattr(orig_fn, "_fathomdb_wrapped", False):

                @functools.wraps(orig_fn)
                def _wrapped_emb_method(
                    *args: Any, _orig: Any = orig_fn, **kwargs: Any
                ) -> Any:
                    if emb_slot_var.get() is not None:
                        return _orig(*args, **kwargs)
                    prompt_val = _extract_prompt_arg(args, kwargs)
                    reservation = authority.reserve(
                        stage="mem0_embed",
                        prompt=prompt_val,
                        max_output_tokens=0,
                        model=embed_model,
                        item_id=item_id_ref[0],
                        kind="embed",
                    )
                    slot: list[dict[str, Any] | None] = [reservation]
                    tok = emb_slot_var.set(slot)
                    try:
                        resp = _orig(*args, **kwargs)
                    finally:
                        emb_slot_var.reset(tok)
                    if slot[0] is not None:
                        authority.reconcile(slot[0], response=resp)
                    return resp

                _wrapped_emb_method._fathomdb_wrapped = True  # type: ignore[attr-defined]
                setattr(embedder, method_name, _wrapped_emb_method)
                emb_wrapped_outer = True

        if not (emb_wrapped_inner or emb_wrapped_outer):
            raise _common.UnboundedSpendingError(
                f"unbounded_provider_spend: cannot wrap remote Mem0 embedder ({embed_provider})"
            )


_MEM0_INTERNAL_STAGES = {"mem0_llm", "mem0_embed"}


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
    storage_root = Path(ctx["checkpoint_root"]) if ctx.get("checkpoint_root") else Path(artifact_root)
    storage_root.mkdir(parents=True, exist_ok=True)
    store = _common.CheckpointStore(
        ckpt_root,
        identity=_common.build_checkpoint_identity(
            adapter="mem0_track2",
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
    default_user_id = str(settings.get("user_id", "track2-user"))

    docs = _normalize_corpus(inputs["corpus"], inputs.get("sessions"))
    queries = _normalize_queries(inputs["queries"])
    gold_map = _normalize_gold(inputs["gold"])

    memory: Any = None
    dry_index: list[tuple[dict[str, Any], list[float]]] = []
    summary_path = Path(artifact_root) / "summary.json"
    summary_path.parent.mkdir(parents=True, exist_ok=True)
    ingest_marker = storage_root / "mem0_ingest.done.json"
    item_id_ref: list[str | None] = [None]

    def _current_internal_usage() -> dict[str, float | int]:
        store.reload_spend_ledger()
        return store.spend_totals(stages=_MEM0_INTERNAL_STAGES)

    def _write_blocked_summary(
        reason: str,
        detail: str | None = None,
    ) -> dict[str, Any]:
        store.reload_spend_ledger()
        totals = store.totals()
        internal_usage = _current_internal_usage()
        summary_path.write_text(
            json.dumps(
                {
                    "schema_version": "competitive.track2-detail.v1",
                    "adapter": "mem0_track2",
                    "mem0_version": getattr(mem0_mod, "__version__", "unknown"),
                    "dry_run": client.dry_run,
                    "blocked": True,
                    "reason": reason,
                    "detail": detail or reason,
                    "cost_usd": float(totals.get("cost_usd", 0.0)),
                    "internal_usage": internal_usage,
                    "totals": totals,
                },
                indent=2,
                allow_nan=False,
            )
            + "\n",
            encoding="utf-8",
        )
        return _blocked_result(definition, summary_path, reason=reason)

    reps = int(measurement["repetitions"])
    if client.dry_run:
        dry_index = [(doc, _deterministic_embed(doc["body"])) for doc in docs]
    else:
        pending_qids = {
            q["id"]
            for rep in range(reps)
            for q in queries
            if not store.is_done(f"{q['id']}@r{rep}" if reps > 1 else q["id"])
        }
        pending_queries = [q for q in queries if q["id"] in pending_qids]
        if pending_queries:
            mem0_cfg = _build_mem0_config(
                storage_root,
                settings,
                client._api_model_name(),
                override=ctx.get("mem0_config"),
            )
            embed_cfg = mem0_cfg.get("embedder") if isinstance(mem0_cfg, dict) else {}
            embed_provider = str(
                (embed_cfg.get("provider") if isinstance(embed_cfg, dict) else None)
                or settings.get("mem0_embed_provider", "huggingface")
            )
            embed_model = str(
                ((embed_cfg.get("config") or {}).get("model") if isinstance(embed_cfg, dict) else None)
                or settings.get("embed_model", "models/text-embedding-004")
            )
            try:
                memory = mem0_mod.Memory.from_config(mem0_cfg)
                _wrap_mem0_authority(
                    memory,
                    client.authority,
                    llm_model=client._api_model_name(),
                    embed_provider=embed_provider,
                    embed_model=embed_model,
                    max_output_tokens=client.authority.internal_max_output_tokens,
                    item_id_ref=item_id_ref,
                )
                if not ingest_marker.is_file():
                    item_id_ref[0] = None
                    for doc in docs:
                        client.authority.check_budget(0.0)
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
            except (_common.BudgetExceededError, _common.UnboundedSpendingError) as exc:
                return _write_blocked_summary(
                    _common.blocked_reason_for_spend_error(exc), str(exc)
                )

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
            uid = str(q.get("user_id") or default_user_id)
            try:
                client.authority.sync_from_store()
                client.authority.check_budget(0.0)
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
                    if memory is None:
                        raise RuntimeError("Mem0 memory client is not initialized")
                    item_id_ref[0] = item_id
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
                    client.authority.sync_from_store()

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
                return _write_blocked_summary(
                    _common.blocked_reason_for_spend_error(exc), str(exc)
                )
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

    store.reload_spend_ledger()
    totals = store.totals()
    internal_usage = _current_internal_usage()
    if float(totals["cost_usd"]) > client.cap_usd:
        return _write_blocked_summary("budget_exceeded")

    metrics = _common.filter_output_metrics(_aggregate_answer_metrics(item_results, totals), ctx)
    summary_path.write_text(
        json.dumps(
            {
                "schema_version": "competitive.track2-detail.v1",
                "adapter": "mem0_track2",
                "mem0_version": getattr(mem0_mod, "__version__", "unknown"),
                "dry_run": client.dry_run,
                **_common.summarize_judge_methodology(item_results, dry_run=client.dry_run),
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
