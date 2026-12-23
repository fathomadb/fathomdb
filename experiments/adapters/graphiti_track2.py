"""Track 2 Graphiti adapter using graphiti-core[falkordblite,google-genai] (competitive.adapter.v1)."""

from __future__ import annotations

import asyncio
import contextvars
import functools
import hashlib
import inspect
import json
import os
import time
from datetime import UTC, datetime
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


def _import_graphiti() -> Any:
    import graphiti_core

    return graphiti_core


def _parse_dt(value: Any) -> datetime:
    if isinstance(value, str) and value.strip():
        try:
            parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
            return parsed if parsed.tzinfo is not None else parsed.replace(tzinfo=UTC)
        except ValueError:
            pass
    return datetime.now(UTC)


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


def _extract_usage_counts(response: Any) -> tuple[int, int]:
    if response is None:
        return 0, 0
    meta = getattr(response, "usage_metadata", None)
    if meta is None and isinstance(response, dict):
        meta = response.get("usage_metadata") or response.get("usage")
    if meta is None:
        meta = getattr(response, "usage", None)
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
    for key in ("contents", "messages", "prompt", "input_data", "input", "text"):
        if key in kwargs and kwargs[key] is not None:
            return kwargs[key]
    if args:
        return args[0] if len(args) == 1 else list(args)
    return kwargs


def _wrap_graphiti_llm_authority(
    target: Any,
    authority: _common.SharedBudgetAuthority,
    *,
    stage: str,
    model: str,
    max_output_tokens: int,
    item_id_ref: list[str | None],
) -> None:
    if target is None:
        return
    wrapped_inner = False
    outer_slot_var: contextvars.ContextVar[list[dict[str, Any] | None] | None] = (
        contextvars.ContextVar(f"graphiti_llm_outer_slot_{id(target)}", default=None)
    )
    client = getattr(target, "client", None)
    if client is not None:
        aio_models = getattr(getattr(client, "aio", None), "models", None)
        orig_aio_gen = getattr(aio_models, "generate_content", None)
        if callable(orig_aio_gen) and not getattr(orig_aio_gen, "_fathomdb_wrapped", False):

            @functools.wraps(orig_aio_gen)
            async def _wrapped_aio_gen(*args: Any, **kwargs: Any) -> Any:
                prompt_val = _extract_prompt_arg(args, kwargs)
                call_kwargs, eff_out = _common.clamp_genai_generate_config(
                    kwargs, max_output_tokens
                )
                call_model = str(call_kwargs.get("model") or model)
                slot = outer_slot_var.get()
                if slot is not None and slot[0] is not None:
                    outer_res = slot[0]
                    slot[0] = None
                    authority.abort(outer_res, reason="delegated_to_inner")
                reservation = authority.reserve(
                    stage=stage,
                    prompt=prompt_val,
                    max_output_tokens=eff_out,
                    model=call_model,
                    item_id=item_id_ref[0],
                )
                resp = await orig_aio_gen(*args, **call_kwargs)
                authority.reconcile(reservation, response=resp)
                return resp

            _wrapped_aio_gen._fathomdb_wrapped = True  # type: ignore[attr-defined]
            aio_models.generate_content = _wrapped_aio_gen
            wrapped_inner = True

        sync_models = getattr(client, "models", None)
        orig_sync_gen = getattr(sync_models, "generate_content", None)
        if callable(orig_sync_gen) and not getattr(orig_sync_gen, "_fathomdb_wrapped", False):

            @functools.wraps(orig_sync_gen)
            def _wrapped_sync_gen(*args: Any, **kwargs: Any) -> Any:
                prompt_val = _extract_prompt_arg(args, kwargs)
                call_kwargs, eff_out = _common.clamp_genai_generate_config(
                    kwargs, max_output_tokens
                )
                call_model = str(call_kwargs.get("model") or model)
                slot = outer_slot_var.get()
                if slot is not None and slot[0] is not None:
                    outer_res = slot[0]
                    slot[0] = None
                    authority.abort(outer_res, reason="delegated_to_inner")
                reservation = authority.reserve(
                    stage=stage,
                    prompt=prompt_val,
                    max_output_tokens=eff_out,
                    model=call_model,
                    item_id=item_id_ref[0],
                )
                resp = orig_sync_gen(*args, **call_kwargs)
                authority.reconcile(reservation, response=resp)
                return resp

            _wrapped_sync_gen._fathomdb_wrapped = True  # type: ignore[attr-defined]
            sync_models.generate_content = _wrapped_sync_gen
            wrapped_inner = True

    wrapped_outer = False
    orig_gen_resp = getattr(target, "generate_response", None)
    if callable(orig_gen_resp) and not getattr(orig_gen_resp, "_fathomdb_wrapped", False):
        if inspect.iscoroutinefunction(orig_gen_resp):

            @functools.wraps(orig_gen_resp)
            async def _wrapped_async_gen_resp(*args: Any, **kwargs: Any) -> Any:
                if outer_slot_var.get() is not None:
                    return await orig_gen_resp(*args, **kwargs)
                prompt_val = _extract_prompt_arg(args, kwargs)
                reservation = authority.reserve(
                    stage=stage,
                    prompt=prompt_val,
                    max_output_tokens=max_output_tokens,
                    model=model,
                    item_id=item_id_ref[0],
                )
                slot: list[dict[str, Any] | None] = [reservation]
                tok = outer_slot_var.set(slot)
                try:
                    resp = await orig_gen_resp(*args, **kwargs)
                finally:
                    outer_slot_var.reset(tok)
                if slot[0] is not None:
                    authority.reconcile(slot[0], response=resp)
                return resp

            _wrapped_async_gen_resp._fathomdb_wrapped = True  # type: ignore[attr-defined]
            target.generate_response = _wrapped_async_gen_resp
            wrapped_outer = True
        else:

            @functools.wraps(orig_gen_resp)
            def _wrapped_sync_gen_resp(*args: Any, **kwargs: Any) -> Any:
                if outer_slot_var.get() is not None:
                    return orig_gen_resp(*args, **kwargs)
                prompt_val = _extract_prompt_arg(args, kwargs)
                reservation = authority.reserve(
                    stage=stage,
                    prompt=prompt_val,
                    max_output_tokens=max_output_tokens,
                    model=model,
                    item_id=item_id_ref[0],
                )
                slot: list[dict[str, Any] | None] = [reservation]
                tok = outer_slot_var.set(slot)
                try:
                    resp = orig_gen_resp(*args, **kwargs)
                finally:
                    outer_slot_var.reset(tok)
                if slot[0] is not None:
                    authority.reconcile(slot[0], response=resp)
                return resp

            _wrapped_sync_gen_resp._fathomdb_wrapped = True  # type: ignore[attr-defined]
            target.generate_response = _wrapped_sync_gen_resp
            wrapped_outer = True

    if not (wrapped_inner or wrapped_outer):
        raise _common.UnboundedSpendingError(
            f"unbounded_provider_spend: cannot wrap Graphiti {stage} client"
        )


def _wrap_graphiti_embedder_authority(
    embedder: Any,
    authority: _common.SharedBudgetAuthority,
    *,
    embed_model: str,
    item_id_ref: list[str | None],
) -> None:
    if embedder is None:
        raise _common.UnboundedSpendingError(
            "unbounded_provider_spend: Graphiti embedder is None and cannot be metered"
        )
    if isinstance(embedder, tuple):
        return
    # Validate embedding model pricing upfront so unknown remote embedders fail closed
    _common.get_model_pricing(embed_model, kind="embed")
    wrapped_inner = False
    emb_slot_var: contextvars.ContextVar[list[dict[str, Any] | None] | None] = (
        contextvars.ContextVar(f"graphiti_emb_outer_slot_{id(embedder)}", default=None)
    )
    client = getattr(embedder, "client", None)
    if client is not None:
        aio_models = getattr(getattr(client, "aio", None), "models", None)
        orig_aio_emb = getattr(aio_models, "embed_content", None)
        if callable(orig_aio_emb) and not getattr(orig_aio_emb, "_fathomdb_wrapped", False):

            @functools.wraps(orig_aio_emb)
            async def _wrapped_aio_emb(*args: Any, **kwargs: Any) -> Any:
                prompt_val = _extract_prompt_arg(args, kwargs)
                call_model = str(kwargs.get("model") or embed_model)
                slot = emb_slot_var.get()
                if slot is not None and slot[0] is not None:
                    outer_res = slot[0]
                    slot[0] = None
                    authority.abort(outer_res, reason="delegated_to_inner")
                reservation = authority.reserve(
                    stage="graphiti_embed",
                    prompt=prompt_val,
                    max_output_tokens=0,
                    model=call_model,
                    item_id=item_id_ref[0],
                    kind="embed",
                )
                resp = await orig_aio_emb(*args, **kwargs)
                authority.reconcile(reservation, response=resp)
                return resp

            _wrapped_aio_emb._fathomdb_wrapped = True  # type: ignore[attr-defined]
            aio_models.embed_content = _wrapped_aio_emb
            wrapped_inner = True

        sync_models = getattr(client, "models", None)
        orig_sync_emb = getattr(sync_models, "embed_content", None)
        if callable(orig_sync_emb) and not getattr(orig_sync_emb, "_fathomdb_wrapped", False):

            @functools.wraps(orig_sync_emb)
            def _wrapped_sync_emb(*args: Any, **kwargs: Any) -> Any:
                prompt_val = _extract_prompt_arg(args, kwargs)
                call_model = str(kwargs.get("model") or embed_model)
                slot = emb_slot_var.get()
                if slot is not None and slot[0] is not None:
                    outer_res = slot[0]
                    slot[0] = None
                    authority.abort(outer_res, reason="delegated_to_inner")
                reservation = authority.reserve(
                    stage="graphiti_embed",
                    prompt=prompt_val,
                    max_output_tokens=0,
                    model=call_model,
                    item_id=item_id_ref[0],
                    kind="embed",
                )
                resp = orig_sync_emb(*args, **kwargs)
                authority.reconcile(reservation, response=resp)
                return resp

            _wrapped_sync_emb._fathomdb_wrapped = True  # type: ignore[attr-defined]
            sync_models.embed_content = _wrapped_sync_emb
            wrapped_inner = True

    wrapped_outer = False
    for method_name in ("create", "create_batch", "embed"):
        orig_fn = getattr(embedder, method_name, None)
        if callable(orig_fn) and not getattr(orig_fn, "_fathomdb_wrapped", False):
            if inspect.iscoroutinefunction(orig_fn):

                @functools.wraps(orig_fn)
                async def _wrapped_async_embed(
                    *args: Any, _orig: Any = orig_fn, **kwargs: Any
                ) -> Any:
                    if emb_slot_var.get() is not None:
                        return await _orig(*args, **kwargs)
                    prompt_val = _extract_prompt_arg(args, kwargs)
                    reservation = authority.reserve(
                        stage="graphiti_embed",
                        prompt=prompt_val,
                        max_output_tokens=0,
                        model=embed_model,
                        item_id=item_id_ref[0],
                        kind="embed",
                    )
                    slot: list[dict[str, Any] | None] = [reservation]
                    tok = emb_slot_var.set(slot)
                    try:
                        resp = await _orig(*args, **kwargs)
                    finally:
                        emb_slot_var.reset(tok)
                    if slot[0] is not None:
                        authority.reconcile(slot[0], response=resp)
                    return resp

                _wrapped_async_embed._fathomdb_wrapped = True  # type: ignore[attr-defined]
                setattr(embedder, method_name, _wrapped_async_embed)
                wrapped_outer = True
            else:

                @functools.wraps(orig_fn)
                def _wrapped_sync_embed(
                    *args: Any, _orig: Any = orig_fn, **kwargs: Any
                ) -> Any:
                    if emb_slot_var.get() is not None:
                        return _orig(*args, **kwargs)
                    prompt_val = _extract_prompt_arg(args, kwargs)
                    reservation = authority.reserve(
                        stage="graphiti_embed",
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

                _wrapped_sync_embed._fathomdb_wrapped = True  # type: ignore[attr-defined]
                setattr(embedder, method_name, _wrapped_sync_embed)
                wrapped_outer = True

    if not (wrapped_inner or wrapped_outer):
        raise _common.UnboundedSpendingError(
            "unbounded_provider_spend: cannot wrap Graphiti embedder"
        )


def _graphiti_edge_to_evidence(edges: list[Any]) -> list[dict[str, Any]]:
    hit_list: list[dict[str, Any]] = []
    for idx, edge in enumerate(edges):
        edge_meta = getattr(edge, "metadata", None) or getattr(edge, "attributes", None)
        meta_doc_id = edge_meta.get("doc_id") if isinstance(edge_meta, dict) else None
        edge_episodes = getattr(edge, "episodes", None)
        ep_id = (
            edge_episodes[0]
            if isinstance(edge_episodes, (list, tuple)) and edge_episodes
            else None
        )
        doc_id = (
            meta_doc_id
            or getattr(edge, "doc_id", None)
            or ep_id
            or getattr(edge, "name", None)
            or getattr(edge, "uuid", None)
            or f"edge-{idx}"
        )
        item: dict[str, Any] = {
            "id": str(doc_id),
            "body": str(getattr(edge, "fact", "") or getattr(edge, "name", "")),
        }
        edge_uuid = getattr(edge, "uuid", None)
        if edge_uuid is not None:
            item["edge_uuid"] = str(edge_uuid)
        edge_gid = getattr(edge, "group_id", None)
        if edge_gid is not None:
            item["group_id"] = str(edge_gid)
        hit_list.append(item)
    return hit_list


class _GraphitiLiveSession:
    """Single open Graphiti driver session supporting per-query retrieval under SharedBudgetAuthority."""

    def __init__(
        self,
        *,
        storage_root: Path,
        group_id: str,
        model_name: str,
        embed_model: str,
        authority: _common.SharedBudgetAuthority,
    ) -> None:
        self.storage_root = Path(storage_root)
        self.group_id = group_id
        self.model_name = model_name
        self.embed_model = embed_model
        self.authority = authority
        self.item_id_ref: list[str | None] = [None]
        self.graphiti: Any = None
        self.ingest_marker = self.storage_root / "graphiti_ingest.done.json"

    async def open_and_ingest(self, docs: list[dict[str, Any]]) -> None:
        from graphiti_core import Graphiti
        from graphiti_core.cross_encoder.gemini_reranker_client import GeminiRerankerClient
        from graphiti_core.driver.falkordb_driver import FalkorDriver
        from graphiti_core.embedder.gemini import GeminiEmbedder, GeminiEmbedderConfig
        from graphiti_core.llm_client.config import LLMConfig
        from graphiti_core.llm_client.gemini_client import GeminiClient
        from redislite.async_falkordb_client import AsyncFalkorDB

        api_key = os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY")
        if not api_key:
            raise RuntimeError("GEMINI_API_KEY must be set for live Graphiti runs")

        self.storage_root.mkdir(parents=True, exist_ok=True)
        db_path = self.storage_root / "graphiti_falkordb.db"
        falkor_db = AsyncFalkorDB(dbfilename=str(db_path))
        driver = FalkorDriver(falkor_db=falkor_db)
        llm_cfg = LLMConfig(api_key=api_key, model=self.model_name)
        llm_client = GeminiClient(config=llm_cfg)
        embedder = GeminiEmbedder(
            config=GeminiEmbedderConfig(api_key=api_key, embedding_model=self.embed_model)
        )
        cross_encoder = GeminiRerankerClient(config=llm_cfg)

        _wrap_graphiti_llm_authority(
            llm_client,
            self.authority,
            stage="graphiti_llm",
            model=self.model_name,
            max_output_tokens=self.authority.internal_max_output_tokens,
            item_id_ref=self.item_id_ref,
        )
        _wrap_graphiti_llm_authority(
            cross_encoder,
            self.authority,
            stage="graphiti_rerank",
            model=self.model_name,
            max_output_tokens=self.authority.internal_max_output_tokens,
            item_id_ref=self.item_id_ref,
        )
        _wrap_graphiti_embedder_authority(
            embedder,
            self.authority,
            embed_model=self.embed_model,
            item_id_ref=self.item_id_ref,
        )

        self.graphiti = Graphiti(
            graph_driver=driver,
            llm_client=llm_client,
            embedder=embedder,
            cross_encoder=cross_encoder,
        )
        await self.graphiti.build_indices_and_constraints()
        if not self.ingest_marker.is_file():
            self.item_id_ref[0] = None
            for doc in docs:
                self.authority.check_budget(0.0)
                await self.graphiti.add_episode(
                    name=doc["id"],
                    episode_body=doc["body"],
                    source_description="track2",
                    reference_time=_parse_dt(doc.get("timestamp")),
                    group_id=str(doc.get("user_id") or self.group_id),
                )
            self.ingest_marker.write_text(
                json.dumps({"docs": len(docs)}, indent=2) + "\n", encoding="utf-8"
            )

    async def search_one(
        self, q: dict[str, Any], *, top_k: int, item_id: str
    ) -> list[dict[str, Any]]:
        assert self.graphiti is not None
        self.authority.check_budget(0.0)
        self.item_id_ref[0] = item_id
        gid = str(q.get("user_id") or self.group_id)
        edges = await self.graphiti.search(q["text"], group_ids=[gid], num_results=top_k)
        return _graphiti_edge_to_evidence(edges)

    async def close(self) -> None:
        if self.graphiti is not None:
            await self.graphiti.close()
            self.graphiti = None


_GRAPHITI_INTERNAL_STAGES = {"graphiti_llm", "graphiti_rerank", "graphiti_embed"}


def run(
    definition: dict[str, Any],
    inputs: dict[str, Path],
    artifact_root: Path,
    *,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run Track 2 LoCoMo / LongMemEval benchmark against Graphiti."""
    if definition["scoreboard"] != "answer":
        raise ValueError("graphiti_track2 only supports scoreboard='answer'")
    graphiti_mod = _import_graphiti()
    ctx = context if context is not None else json.loads(os.environ.get("FATHOMDB_ADAPTER_CONTEXT", "{}"))
    budget = ctx.get("budget")
    client = _common.ReaderJudgeClient(budget)
    ckpt_root = ctx.get("checkpoint_root") or (Path(artifact_root) / "checkpoints")
    storage_root = Path(ctx["checkpoint_root"]) if ctx.get("checkpoint_root") else Path(artifact_root)
    store = _common.CheckpointStore(
        ckpt_root,
        identity=_common.build_checkpoint_identity(
            adapter="graphiti_track2",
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
    group_id = str(settings.get("group_id", "track2-group"))

    docs = _normalize_corpus(inputs["corpus"], inputs.get("sessions"))
    queries = _normalize_queries(inputs["queries"])
    gold_map = _normalize_gold(inputs["gold"])

    dry_episodes: list[tuple[dict[str, Any], list[float]]] = []
    summary_path = Path(artifact_root) / "summary.json"
    summary_path.parent.mkdir(parents=True, exist_ok=True)
    embed_model = str(settings.get("embed_model", "gemini-embedding-001"))

    def _current_internal_usage() -> dict[str, float | int]:
        store.reload_spend_ledger()
        return store.spend_totals(stages=_GRAPHITI_INTERNAL_STAGES)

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
                    "adapter": "graphiti_track2",
                    "graphiti_version": getattr(graphiti_mod, "__version__", "unknown"),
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
    pending_exists = any(
        not store.is_done(f"{q['id']}@r{rep}" if reps > 1 else q["id"])
        for rep in range(reps)
        for q in queries
    )
    if client.dry_run:
        dry_episodes = [(doc, _deterministic_embed(doc["body"])) for doc in docs]

    item_results: list[dict[str, Any]] = []
    resumed_count = 0
    executed_count = 0

    def _execute_query_loop(
        runner: asyncio.Runner | None, session: _GraphitiLiveSession | None
    ) -> dict[str, Any] | None:
        nonlocal resumed_count, executed_count
        for rep in range(reps):
            for q in queries:
                item_id = f"{q['id']}@r{rep}" if reps > 1 else q["id"]
                if store.is_done(item_id):
                    entry = store.get(item_id)
                    assert entry is not None
                    item_results.append(dict(entry["payload"]))
                    resumed_count += 1
                    continue

                t0 = time.perf_counter_ns()
                try:
                    if client.dry_run:
                        q_vec = _deterministic_embed(q["text"])
                        as_of = q.get("as_of")
                        candidates = [
                            (doc, vec)
                            for doc, vec in dry_episodes
                            if (
                                as_of is None
                                or not doc.get("timestamp")
                                or str(doc["timestamp"]) <= str(as_of)
                            )
                        ]
                        scored = sorted(
                            ((_cosine(q_vec, vec), doc) for doc, vec in candidates),
                            key=lambda pair: pair[0],
                            reverse=True,
                        )
                        evidence = [doc for score, doc in scored[:top_k] if score >= min_score]
                    else:
                        assert runner is not None and session is not None
                        evidence = runner.run(
                            session.search_one(q, top_k=top_k, item_id=item_id)
                        )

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
        return None

    if not client.dry_run and pending_exists:
        session = _GraphitiLiveSession(
            storage_root=storage_root,
            group_id=group_id,
            model_name=client._api_model_name(),
            embed_model=embed_model,
            authority=client.authority,
        )
        with asyncio.Runner() as runner:
            try:
                try:
                    runner.run(session.open_and_ingest(docs))
                except (_common.BudgetExceededError, _common.UnboundedSpendingError) as exc:
                    return _write_blocked_summary(
                        _common.blocked_reason_for_spend_error(exc), str(exc)
                    )
                blocked = _execute_query_loop(runner, session)
                if blocked is not None:
                    return blocked
            finally:
                runner.run(session.close())
    else:
        blocked = _execute_query_loop(None, None)
        if blocked is not None:
            return blocked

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
                "adapter": "graphiti_track2",
                "graphiti_version": getattr(graphiti_mod, "__version__", "unknown"),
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
